#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Idempotently relocate moved F3D native files and promote public visibility.

Supports additive `git merge` cutovers on branches that edited or added files
under the pre-split `crates/cadmpeg-codec-f3d/src/{bytes,ids,scoped,records,
history_records,native}` prefixes by reading Git merge stages (`:1:`, `:2:`,
`:3:`) without `git checkout` or `git restore`.
"""

from __future__ import annotations

import argparse
from collections import defaultdict
from dataclasses import dataclass
from pathlib import Path
import re
import subprocess
import sys
import tempfile

OLD_PREFIX = 'crates/cadmpeg-codec-f3d/src/'
NEW_PREFIX = 'crates/cadmpeg-f3d-native/src/'
MOVED_ROOTS = ('bytes', 'ids', 'scoped', 'records', 'history_records', 'native')
TEST_MOD_NAMES = frozenset({'tests', 'test_support'})
TEST_DIRS = frozenset({'tests', 'test_support', 'golden_tests', 'integration_tests'})

MOD_DECL_RE = re.compile(
    r'(?P<vis>pub(?:\s*\(\s*(?:crate|super|self|in\s+[^)]+)\s*\))?\s+)?'
    r'\bmod\s+(?P<name>[A-Za-z_][A-Za-z0-9_]*)\s*(?P<term>[;{])'
)
PUB_CRATE_RE = re.compile(r'\bpub\s*\(\s*crate\s*\)')


@dataclass(frozen=True)
class Action:
    """One relocation, merge, or visibility edit."""

    kind: str
    detail: str


def is_moved_rel(rel_under_src: str) -> bool:
    """Return True if a path relative to `src/` sits under a moved root."""
    parts = rel_under_src.split('/')
    first = parts[0]
    if len(parts) == 1:
        stem = first.removesuffix('.rs')
        return stem in MOVED_ROOTS and first.endswith('.rs')
    return first in MOVED_ROOTS


def map_old_to_new(path: str) -> str | None:
    """Map a repository-relative pre-split path to its `cadmpeg-f3d-native` path."""
    if not path.startswith(OLD_PREFIX):
        return None
    rel = path.removeprefix(OLD_PREFIX)
    if not is_moved_rel(rel):
        return None
    return NEW_PREFIX + rel


def is_test_path(path: Path) -> bool:
    """Return True if a source path belongs to tests or test support."""
    parts = list(path.with_suffix('').parts)
    if any(part in TEST_DIRS or part.endswith('_tests') for part in parts):
        return True
    return False


def mask_comments_and_strings(source: str) -> str:
    """Replace comments, string literals, and char literals with spaces, keeping newlines."""
    data = source
    out = list(data)
    n = len(data)
    i = 0

    def blank(start: int, end: int) -> None:
        for idx in range(start, min(end, n)):
            if out[idx] != '\n':
                out[idx] = ' '

    def is_ident(ch: str) -> bool:
        return ch.isalnum() or ch == '_'

    while i < n:
        ch = data[i]
        # Raw strings: r#"..."#, br#"..."#, cr#"..."#
        if (i == 0 or not is_ident(data[i - 1])) and ch in ('r', 'b', 'c'):
            j = i
            if ch in ('b', 'c'):
                j += 1
            if j < n and data[j] == 'r':
                k = j + 1
                while k < n and data[k] == '#':
                    k += 1
                if k < n and data[k] == '"':
                    hashes = k - (j + 1)
                    end_marker = '"' + ('#' * hashes)
                    pos = data.find(end_marker, k + 1)
                    end = n if pos == -1 else pos + len(end_marker)
                    blank(i, end)
                    i = end
                    continue
        # Line comment
        if ch == '/' and i + 1 < n and data[i + 1] == '/':
            end = data.find('\n', i + 2)
            end = n if end == -1 else end
            blank(i, end)
            i = end
            continue
        # Nested block comment
        if ch == '/' and i + 1 < n and data[i + 1] == '*':
            depth = 1
            j = i + 2
            while j < n and depth > 0:
                if data[j] == '/' and j + 1 < n and data[j + 1] == '*':
                    depth += 1
                    j += 2
                elif data[j] == '*' and j + 1 < n and data[j + 1] == '/':
                    depth -= 1
                    j += 2
                else:
                    j += 1
            blank(i, j)
            i = j
            continue
        # Byte / C string literal
        if ch in ('b', 'c') and i + 1 < n and data[i + 1] == '"' and (i == 0 or not is_ident(data[i - 1])):
            j = i + 2
            while j < n:
                if data[j] == '\\':
                    j += 2
                elif data[j] == '"':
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
                if data[j] == '\\':
                    j += 2
                elif data[j] == '"':
                    j += 1
                    break
                else:
                    j += 1
            blank(i, j)
            i = j
            continue
        # Char literal (avoid lifetimes like `'a`)
        if ch == '\'' and i + 1 < n:
            if data[i + 1] == '\\':
                j = i + 2
                while j < n and j < i + 10 and data[j] != '\n':
                    if data[j] == '\'':
                        blank(i, j + 1)
                        i = j + 1
                        break
                    j += 1
                else:
                    i += 1
                continue
            if i + 2 < n and data[i + 2] == '\'' and data[i + 1] != '\n':
                blank(i, i + 3)
                i += 3
                continue
        i += 1

    return ''.join(out)


def find_matching_brace(masked: str, open_at: int) -> int | None:
    """Return index of the `}` matching `{` at `open_at`, or None if unbalanced."""
    depth = 0
    for idx in range(open_at, len(masked)):
        if masked[idx] == '{':
            depth += 1
        elif masked[idx] == '}':
            depth -= 1
            if depth == 0:
                return idx
    return None


def find_attr_span_before(masked: str, pos: int) -> str:
    """Return preceding attribute text contiguous with `pos`."""
    cursor = pos
    chunks: list[str] = []
    while True:
        while cursor > 0 and masked[cursor - 1].isspace():
            cursor -= 1
        if cursor == 0 or masked[cursor - 1] != ']':
            break
        depth = 0
        start = cursor - 1
        while start >= 0:
            if masked[start] == ']':
                depth += 1
            elif masked[start] == '[':
                depth -= 1
                if depth == 0:
                    break
            start -= 1
        if start < 0:
            break
        hash_pos = start - 1
        while hash_pos >= 0 and masked[hash_pos].isspace():
            hash_pos -= 1
        if hash_pos < 0 or masked[hash_pos] != '#':
            break
        chunks.append(masked[hash_pos:cursor])
        cursor = hash_pos
    return ''.join(reversed(chunks))


def is_cfg_test_attr(attr_text: str) -> bool:
    compact = ''.join(attr_text.split())
    return 'cfg(test)' in compact


def _promote_span(
    source: str,
    masked: str,
    start: int,
    end: int,
    *,
    is_scoped_rs: bool,
    child_mods_out: list[str],
) -> str:
    """Promote `pub(crate)` -> `pub` inside a public module span `[start, end)`.

    Skips private submodules (`mod foo;`, `mod foo { ... }`, `pub(super) mod foo`),
    test submodules (`tests`, `test_support`), and inline `#[cfg(test)] mod ... { ... }`,
    except `mod sequential { ... }` in `scoped.rs`.
    """
    skip_ranges: list[tuple[int, int]] = []
    replacements: list[tuple[int, int, str]] = []

    cursor = start
    depth = 0
    scan_pos = start

    while True:
        match = MOD_DECL_RE.search(masked, cursor, end)
        if match is None:
            break
        m_start = match.start()
        for ch in masked[scan_pos:m_start]:
            if ch == '{':
                depth += 1
            elif ch == '}' and depth > 0:
                depth -= 1
        scan_pos = m_start
        # Only inspect top-level module declarations within this span.
        if depth != 0:
            cursor = match.end()
            continue

        vis = (match.group('vis') or '').strip()
        name = match.group('name')
        term = match.group('term')
        attrs = find_attr_span_before(masked, m_start)
        is_test_mod = name in TEST_MOD_NAMES or is_cfg_test_attr(attrs)
        is_scoped_seq = is_scoped_rs and name == 'sequential'
        vis_compact = ''.join(vis.split())

        if is_test_mod and not is_scoped_seq:
            if term == '{':
                close = find_matching_brace(masked, match.end() - 1)
                if close is None:
                    raise ValueError(f'unbalanced brace in module {name}')
                skip_ranges.append((m_start, close + 1))
                cursor = close + 1
            else:
                skip_ranges.append((m_start, match.end()))
                cursor = match.end()
            continue

        is_pub = vis_compact == 'pub'
        is_pub_crate = vis_compact == 'pub(crate)'

        if is_scoped_seq and not is_pub:
            # Promote `mod sequential` or `pub(crate) mod sequential` to `pub mod sequential`.
            mod_kw = match.start('name')
            # Find start of `mod` keyword before `name`.
            mod_pos = masked.rfind('mod', m_start, mod_kw)
            if vis:
                replacements.append((m_start, mod_pos, 'pub '))
            else:
                replacements.append((mod_pos, mod_pos, 'pub '))
            if term == '{':
                close = find_matching_brace(masked, match.end() - 1)
                if close is None:
                    raise ValueError(f'unbalanced brace in module {name}')
                # Recurse into sequential body and mark outer range handled.
                inner = _promote_span(
                    source, masked, match.end(), close,
                    is_scoped_rs=False, child_mods_out=[],
                )
                replacements.append((match.end(), close, inner))
                skip_ranges.append((m_start, close + 1))
                cursor = close + 1
            else:
                child_mods_out.append(name)
                cursor = match.end()
            continue

        if is_pub or is_pub_crate:
            if is_pub_crate:
                vis_match = PUB_CRATE_RE.match(masked, m_start)
                if vis_match is not None:
                    replacements.append((vis_match.start(), vis_match.end(), 'pub'))
            if term == '{':
                close = find_matching_brace(masked, match.end() - 1)
                if close is None:
                    raise ValueError(f'unbalanced brace in module {name}')
                inner = _promote_span(
                    source, masked, match.end(), close,
                    is_scoped_rs=False, child_mods_out=[],
                )
                replacements.append((match.end(), close, inner))
                skip_ranges.append((m_start, close + 1))
                cursor = close + 1
            else:
                child_mods_out.append(name)
                cursor = match.end()
            continue

        # Private or `pub(super)` / `pub(in ...)` submodule: preserve everything inside.
        if term == '{':
            close = find_matching_brace(masked, match.end() - 1)
            if close is None:
                raise ValueError(f'unbalanced brace in module {name}')
            skip_ranges.append((m_start, close + 1))
            cursor = close + 1
        else:
            cursor = match.end()

    def in_skip(pos: int) -> bool:
        return any(s <= pos < e for s, e in skip_ranges)

    for match in PUB_CRATE_RE.finditer(masked, start, end):
        if in_skip(match.start()):
            continue
        # Ensure we don't overlap an already-queued replacement (e.g. `pub(crate) mod ...`).
        if any(not (match.end() <= rs or match.start() >= re_) for rs, re_, _ in replacements):
            continue
        replacements.append((match.start(), match.end(), 'pub'))

    if not replacements:
        return source[start:end]

    # Apply replacements from end to start.
    replacements.sort(key=lambda item: (item[0], item[1]), reverse=True)
    result = source[start:end]
    for r_start, r_end, text in replacements:
        result = result[:r_start - start] + text + result[r_end - start:]
    return result


def resolve_child_mod(parent_file: Path, src_root: Path, mod_name: str) -> Path | None:
    """Resolve `mod <mod_name>;` declared in `parent_file` to its `.rs` file."""
    if parent_file.name in ('lib.rs', 'mod.rs'):
        base_dir = parent_file.parent
    else:
        base_dir = parent_file.with_suffix('')
    candidates = [base_dir / f'{mod_name}.rs', base_dir / mod_name / 'mod.rs']
    for candidate in candidates:
        if candidate.is_file() and candidate.resolve().is_relative_to(src_root.resolve()):
            return candidate
    return None


def discover_public_root_modules(lib_rs: Path) -> list[str]:
    """Return all non-test top-level `pub mod <name>;` names in `lib.rs`."""
    source = lib_rs.read_text(encoding='utf-8')
    masked = mask_comments_and_strings(source)
    roots: list[str] = []
    depth = 0
    scan_pos = 0
    cursor = 0
    while True:
        match = MOD_DECL_RE.search(masked, cursor)
        if match is None:
            break
        for ch in masked[scan_pos:match.start()]:
            if ch == '{':
                depth += 1
            elif ch == '}' and depth > 0:
                depth -= 1
        scan_pos = match.start()
        if depth == 0 and match.group('term') == ';':
            vis = ''.join((match.group('vis') or '').split())
            name = match.group('name')
            if vis == 'pub' and name not in TEST_MOD_NAMES:
                roots.append(name)
        cursor = match.end()
    return roots


def promote_public_tree(repo_root: Path, *, check: bool) -> list[Action]:
    """Idempotently promote `pub(crate)` -> `pub` in `cadmpeg-f3d-native`'s public modules."""
    src_root = repo_root / NEW_PREFIX.rstrip('/')
    lib_rs = src_root / 'lib.rs'
    if not lib_rs.is_file():
        return []

    actions: list[Action] = []
    visited: set[Path] = set()
    queue: list[Path] = []
    for mod_name in discover_public_root_modules(lib_rs):
        child = resolve_child_mod(lib_rs, src_root, mod_name)
        if child is not None:
            queue.append(child)

    while queue:
        path = queue.pop(0)
        resolved = path.resolve()
        if resolved in visited or is_test_path(path.relative_to(src_root)):
            continue
        visited.add(resolved)

        source = path.read_text(encoding='utf-8')
        masked = mask_comments_and_strings(source)
        child_mods: list[str] = []
        rel_posix = path.relative_to(src_root).as_posix()
        updated = _promote_span(
            source,
            masked,
            0,
            len(source),
            is_scoped_rs=(rel_posix == 'scoped.rs'),
            child_mods_out=child_mods,
        )
        if updated != source:
            repo_rel = path.relative_to(repo_root).as_posix()
            actions.append(Action('promote', repo_rel))
            if not check:
                path.write_text(updated, encoding='utf-8')

        for mod_name in child_mods:
            if mod_name in TEST_MOD_NAMES:
                continue
            child = resolve_child_mod(path, src_root, mod_name)
            if child is not None and child.resolve() not in visited:
                queue.append(child)

    return actions


def _git_bytes(repo_root: Path, *args: str, check: bool = True) -> subprocess.CompletedProcess[bytes]:
    return subprocess.run(['git', *args], cwd=repo_root, capture_output=True, check=check)


def _stage_bytes(repo_root: Path, stage: int, path: str) -> bytes | None:
    proc = _git_bytes(repo_root, 'show', f':{stage}:{path}', check=False)
    return proc.stdout if proc.returncode == 0 else None


def _read_unmerged_stages(repo_root: Path) -> dict[str, dict[int, str]]:
    """Return `{path: {stage_int: oid}}` from `git ls-files -u -z`."""
    proc = _git_bytes(repo_root, 'ls-files', '-u', '-z', check=True)
    stages: dict[str, dict[int, str]] = defaultdict(dict)
    for entry in proc.stdout.split(b'\0'):
        if not entry:
            continue
        meta, _, raw_path = entry.partition(b'\t')
        parts = meta.decode('utf-8').split()
        if len(parts) != 3:
            continue
        oid, stage = parts[1], int(parts[2])
        stages[raw_path.decode('utf-8')][stage] = oid
    return dict(stages)


def _merge_three_way(repo_root: Path, dest_bytes: bytes, base_bytes: bytes | None, other_bytes: bytes) -> tuple[int, bytes]:
    with tempfile.TemporaryDirectory() as tmp:
        dest_p = Path(tmp) / 'dest'
        base_p = Path(tmp) / 'base'
        other_p = Path(tmp) / 'other'
        dest_p.write_bytes(dest_bytes)
        base_p.write_bytes(base_bytes if base_bytes is not None else b'')
        other_p.write_bytes(other_bytes)
        proc = subprocess.run(
            ['git', 'merge-file', '-p', str(dest_p), str(base_p), str(other_p)],
            cwd=repo_root,
            capture_output=True,
            check=False,
        )
        return proc.returncode, proc.stdout


def collect_public_module_paths(repo_root: Path) -> set[Path]:
    """Return resolved paths of all non-test public modules under `cadmpeg-f3d-native/src`."""
    src_root = repo_root / NEW_PREFIX.rstrip('/')
    lib_rs = src_root / 'lib.rs'
    if not lib_rs.is_file():
        return set()
    public_paths: set[Path] = set()
    queue: list[Path] = []
    for mod_name in discover_public_root_modules(lib_rs):
        child = resolve_child_mod(lib_rs, src_root, mod_name)
        if child is not None:
            queue.append(child)
    while queue:
        path = queue.pop(0)
        resolved = path.resolve()
        if resolved in public_paths or is_test_path(path.relative_to(src_root)):
            continue
        public_paths.add(resolved)
        source = path.read_text(encoding='utf-8')
        masked = mask_comments_and_strings(source)
        child_mods: list[str] = []
        rel_posix = path.relative_to(src_root).as_posix()
        _promote_span(
            source, masked, 0, len(source),
            is_scoped_rs=(rel_posix == 'scoped.rs'), child_mods_out=child_mods,
        )
        for mod_name in child_mods:
            if mod_name in TEST_MOD_NAMES:
                continue
            child = resolve_child_mod(path, src_root, mod_name)
            if child is not None and child.resolve() not in public_paths:
                queue.append(child)
    return public_paths


def promote_text_for_path(raw: bytes, rel_under_src: str) -> bytes:
    """Apply public-module `pub(crate)` -> `pub` promotion to UTF-8 Rust source bytes."""
    try:
        source = raw.decode('utf-8')
    except UnicodeDecodeError:
        return raw
    masked = mask_comments_and_strings(source)
    updated = _promote_span(
        source, masked, 0, len(source),
        is_scoped_rs=(rel_under_src == 'scoped.rs'), child_mods_out=[],
    )
    return updated.encode('utf-8')


def relocate_moved_paths(repo_root: Path, *, check: bool) -> tuple[list[Action], list[str]]:
    """Relocate conflicted and unconflicted files under `OLD_PREFIX` moved roots."""
    actions: list[Action] = []
    errors: list[str] = []

    public_paths = collect_public_module_paths(repo_root)
    stages_map = _read_unmerged_stages(repo_root)
    handled_old: set[str] = set()

    for old_path in sorted(stages_map):
        new_path = map_old_to_new(old_path)
        if new_path is None:
            continue
        handled_old.add(old_path)
        stage_ids = stages_map[old_path]
        has_2 = 2 in stage_ids
        has_3 = 3 in stage_ids
        if has_2 and has_3:
            errors.append(f'refusing ambiguous dual-sided conflict at {old_path} (stages 2 and 3 both exist)')
            continue
        surviving_stage = 2 if has_2 else (3 if has_3 else None)
        if surviving_stage is None:
            errors.append(f'refusing unexpected stage set {sorted(stage_ids)} at {old_path}')
            continue

        other_bytes = _stage_bytes(repo_root, surviving_stage, old_path)
        base_bytes = _stage_bytes(repo_root, 1, old_path)
        if other_bytes is None:
            errors.append(f'cannot read :{surviving_stage}:{old_path}')
            continue

        dest_file = repo_root / new_path
        if dest_file.is_file():
            dest_bytes = dest_file.read_bytes()
            rel_under_src = new_path.removeprefix(NEW_PREFIX)
            merge_base = base_bytes
            merge_other = other_bytes
            if dest_file.resolve() in public_paths:
                merge_other = promote_text_for_path(other_bytes, rel_under_src)
                if base_bytes is not None:
                    merge_base = promote_text_for_path(base_bytes, rel_under_src)
            if dest_bytes == other_bytes or dest_bytes == merge_other:
                actions.append(Action('drop-duplicate', f'{old_path} -> {new_path}'))
                if not check:
                    _git_bytes(repo_root, 'rm', '-f', '--ignore-unmatch', '--', old_path)
                    _git_bytes(repo_root, 'add', '--', new_path)
                continue
            code, merged = _merge_three_way(repo_root, dest_bytes, merge_base, merge_other)
            if code != 0:
                if not check:
                    dest_file.write_bytes(merged)
                errors.append(
                    f'three-way merge conflict relocating :{surviving_stage}:{old_path} into {new_path}'
                )
                continue
            actions.append(Action('merge-relocate', f'{old_path} -> {new_path}'))
            if not check:
                dest_file.write_bytes(merged)
                _git_bytes(repo_root, 'rm', '-f', '--ignore-unmatch', '--', old_path)
                _git_bytes(repo_root, 'add', '--', new_path)
        else:
            actions.append(Action('relocate-stage', f':{surviving_stage}:{old_path} -> {new_path}'))
            if not check:
                dest_file.parent.mkdir(parents=True, exist_ok=True)
                dest_file.write_bytes(other_bytes)
                _git_bytes(repo_root, 'rm', '-f', '--ignore-unmatch', '--', old_path)
                _git_bytes(repo_root, 'add', '--', new_path)

    # Relocate any remaining tracked or untracked files still sitting under moved prefixes.
    candidates: list[str] = []
    tracked_proc = _git_bytes(repo_root, 'ls-files', '-z', '--', OLD_PREFIX, check=True)
    for raw in tracked_proc.stdout.split(b'\0'):
        if raw:
            p = raw.decode('utf-8')
            if p not in handled_old and map_old_to_new(p) is not None and (repo_root / p).is_file():
                candidates.append(p)
    untracked_proc = _git_bytes(
        repo_root, 'ls-files', '--others', '--exclude-standard', '-z', '--', OLD_PREFIX, check=True
    )
    for raw in untracked_proc.stdout.split(b'\0'):
        if raw:
            p = raw.decode('utf-8')
            if p not in handled_old and map_old_to_new(p) is not None and (repo_root / p).is_file():
                candidates.append(p)

    tracked_set = {
        raw.decode('utf-8')
        for raw in tracked_proc.stdout.split(b'\0')
        if raw
    }

    for old_path in sorted(set(candidates)):
        new_path = map_old_to_new(old_path)
        assert new_path is not None
        src_file = repo_root / old_path
        dest_file = repo_root / new_path
        src_bytes = src_file.read_bytes()
        if dest_file.is_file():
            if dest_file.read_bytes() == src_bytes:
                actions.append(Action('drop-duplicate', f'{old_path} -> {new_path}'))
                if not check:
                    if old_path in tracked_set:
                        _git_bytes(repo_root, 'rm', '-f', '--', old_path)
                    else:
                        src_file.unlink()
            else:
                errors.append(f'collision: both {old_path} and {new_path} exist with different contents')
            continue
        actions.append(Action('relocate', f'{old_path} -> {new_path}'))
        if not check:
            dest_file.parent.mkdir(parents=True, exist_ok=True)
            dest_file.write_bytes(src_bytes)
            if old_path in tracked_set:
                _git_bytes(repo_root, 'rm', '-f', '--', old_path)
                _git_bytes(repo_root, 'add', '--', new_path)
            else:
                src_file.unlink()

    return actions, errors


def migrate(repo_root: Path, *, check: bool) -> tuple[list[Action], list[str]]:
    """Run relocation and visibility promotion."""
    actions, errors = relocate_moved_paths(repo_root, check=check)
    promote_actions = promote_public_tree(repo_root, check=check)
    return [*actions, *promote_actions], errors


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--check', action='store_true', help='report pending changes without editing')
    parser.add_argument('--root', type=Path, default=None, help='repository root (default: cwd/git root)')
    args = parser.parse_args(argv)

    if args.root is None:
        proc = subprocess.run(
            ['git', 'rev-parse', '--show-toplevel'], capture_output=True, text=True, check=True
        )
        root = Path(proc.stdout.strip())
    else:
        root = args.root.resolve()

    actions, errors = migrate(root, check=args.check)
    for err in errors:
        print(f'error: {err}', file=sys.stderr)
    if args.check:
        if errors:
            return 1
        if actions:
            for action in actions:
                print(f'pending {action.kind}: {action.detail}')
            return 1
        print('ok')
        return 0
    for action in actions:
        print(f'{action.kind}: {action.detail}')
    return 1 if errors else 0


if __name__ == '__main__':
    raise SystemExit(main())
