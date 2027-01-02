#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Select changed workspace packages and their transitive dependents for CI.

Unknown inputs select the full gate. Python tooling changes still run all static
checks, but do not compile Rust.
"""

from __future__ import annotations

import argparse
import functools
import json
import os
from pathlib import Path, PurePosixPath
import re
import shutil
import subprocess
import tomllib

try:
    from . import ci_codec_families
except ImportError:
    try:
        import ci_codec_families
    except ImportError:
        import importlib.util as _importlib_util
        _spec = _importlib_util.spec_from_file_location(
            'ci_codec_families', Path(__file__).with_name('ci_codec_families.py'))
        if _spec is None or _spec.loader is None:
            raise ImportError('cannot load ci_codec_families.py')
        ci_codec_families = _importlib_util.module_from_spec(_spec)
        _spec.loader.exec_module(ci_codec_families)


# These tools are covered by the complete Python suite and static CI checks.
# New tools remain unclassified until their build inputs have been reviewed.
PYTHON_ONLY = {
    'check-build-reuse.py', 'check-codec-facade.py', 'check-corpus-budget.py',
    'check-crate-package.py', 'check-deny-census.py',
    'check-dialect-support.py', 'check-dialects.py', 'check-doc-anchors.py',
    'check-fmt.py', 'check-fuzz-seeds.py', 'check-resource-caps.py',
    'check-source-policy.py', 'check-rust-policy.py', 'cut_release.py',
    'dialect_support_data.py', 'migrate-f3d-native-crate.py', 'move-f3d-native-tests.py', 'name-validation-rules.py', 'release-notes.py',
    'render-format-support.py', 'generate-annex-a.py', 'rewrite-f3d-native-callers.py',
    'split-f3d-open-items.py',
    'split-f3d-spec.py',
    'perf_gate.py', 'perf_inputs.py',
}
PYTHON_ONLY |= {'test_' + name.replace('-', '_') for name in PYTHON_ONLY}
# The pre-PR checker, its per-check modules and their tests read no Rust build
# input: scripts/preflight.py, scripts/preflight_*.py and scripts/test_preflight*.py.
PREFLIGHT_TOOL = re.compile(r'scripts/(?:preflight(?:_\w+)?|test_preflight\w*)\.py')

# Files that no Rust target reads.
STATIC_ONLY = {
    'AGENTS.md', 'CLAUDE.md', 'CONTRIBUTING.md', 'LEGAL.md', 'LICENSE',
    'LICENSE-docs', 'README.md', 'SECURITY.md', '.gitignore',
    'docs/allocation-boundaries.toml', 'docs/arithmetic-boundaries.toml', 'docs/codec-facade.toml',
    'docs/evaluations.toml', 'docs/indexing-boundaries.toml', 'docs/module-layers.toml',
    'corpus/README.md', 'corpus/manifest.example.toml',
    '.github/PULL_REQUEST_TEMPLATE.md', '.github/dependabot.yml',
}

# Single-codec CLI builds in the feature-gate job, by output name.
SINGLE_CODEC_GATES = {'sldprt_cli': 'cadmpeg-codec-sldprt', 'step_cli': 'cadmpeg-codec-step'}

# Native-extension allowlists for newly added fixtures under `corpus/`.
# Multi-format control dirs (`alibre`, `sldprt`, `ironcad`) accept only their
# own native extensions; control twins, scripts, `iges-envelope-a.toml`, and
# `nist-pmi/` fail closed.
CORPUS_CODEC_DIRS = (
    ('corpus/f3d/', 'cadmpeg-codec-f3d', frozenset({'.f3d', '.f3z'})),
    ('corpus/freecad_fcstd/fixtures/', 'cadmpeg-codec-freecad', frozenset({'.fcstd'})),
    ('corpus/alibre/', 'cadmpeg-codec-alibre', frozenset({'.ad_prt', '.ad_asm', '.ad_smp'})),
    ('corpus/sldprt/', 'cadmpeg-codec-sldprt', frozenset({'.sldprt'})),
    ('corpus/ironcad/', 'cadmpeg-codec-ironcad', frozenset({'.ics'})),
)

# Read by the layout-table test.
LAYOUT_TABLE_INPUTS = ('docs/formats/', 'docs/layouts/')
LAYOUT_TEST_INPUTS = ('crates/cadmpeg-layout-tables/',)

# Files outside every package whose only Rust readers are found by `readers`.
EMBEDDED_ONLY = {'docs/dialect-id-conformance.toml'}

# `golden_unknown_key_sweep` in cadmpeg-test-support walks these by directory.
GOLDEN_DOCUMENT = re.compile(r'crates/[^/]+/tests/golden/.*\.json')

INCLUDE = re.compile(r'include_(?:str|bytes)!\(\s*(concat!\(\s*env!\("CARGO_MANIFEST_DIR"\)\s*,\s*)?"([^"]*)"')
# Tests join these to `CARGO_MANIFEST_DIR` and read the result at run time.
SIBLING = re.compile(r'"(\.\./[^"]*)"')


@functools.cache
def readers(root: Path, members: tuple[tuple[str, str], ...]) -> dict[str, frozenset[str]]:
    """Map each repository path that a package's Rust source embeds or reads to the packages."""
    found: dict[str, set[str]] = {}
    rg = shutil.which('rg')
    rg_hits: set[Path] | None = None
    if rg is not None and len(members) >= 8:
        dirs = [str(root / directory) for directory, _ in members if (root / directory).is_dir()]
        if dirs:
            result = subprocess.run(
                [rg, '--no-config', '-l', '-0', '-g', '*.rs', '-e', r'include_(?:str|bytes)!|\.\./', *dirs],
                capture_output=True, text=True, errors='replace',
            )
            if result.returncode in (0, 1):
                rg_hits = {Path(entry).resolve() for entry in result.stdout.split('\0') if entry}
    for directory, name in members:
        manifest_dir = root / directory
        if rg_hits is not None:
            resolved_dir = manifest_dir.resolve()
            sources = sorted(path for path in rg_hits if resolved_dir in path.parents)
        else:
            sources = sorted(manifest_dir.rglob('*.rs'))
        for source in sources:
            text = source.read_text(errors='replace')
            has_include = 'include_' in text
            has_sibling = '../' in text
            if not has_include and not has_sibling:
                continue
            targets = [os.path.normpath(f'{manifest_dir}{literal}' if manifest_relative
                                        else source.parent / literal)
                       for manifest_relative, literal in INCLUDE.findall(text)] if has_include else []
            if has_sibling:
                rest = INCLUDE.sub('', text) if has_include else text
                targets += [os.path.normpath(manifest_dir / literal)
                            for literal in SIBLING.findall(rest)]
            for target in map(Path, targets):
                if target.is_relative_to(root) and not manifest_dir.is_relative_to(target):
                    found.setdefault(target.relative_to(root).as_posix(), set()).add(name)
    return {path: frozenset(names) for path, names in found.items()}


def is_cache_key_input(path: str) -> bool:
    """Whether `path` is hashed into the Swatinem/rust-cache key."""
    name = Path(path).name
    return (name in {'Cargo.toml', 'Cargo.lock', 'rust-toolchain', 'rust-toolchain.toml'}
            or path.endswith('.cargo/config.toml'))


def ci_calls_workflows(root: Path) -> bool:
    workflow = root / '.github/workflows/ci.yml'
    return not workflow.is_file() or bool(re.search(
        r'\buses:\s*[\'"]?\./\.github/workflows/', workflow.read_text()))


def lock_dependents(old: str, new: str, names: set[str]) -> set[str]:
    """Return the workspace packages that reach a package whose lock entry changed."""
    graphs = []
    entries = []
    for text in (old, new):
        packages = tomllib.loads(text).get('package', [])
        reverse: dict[str, set[str]] = {}
        entry = set()
        for package in packages:
            dependencies = tuple(sorted(package.get('dependencies', [])))
            if 'source' in package:
                key = (package['name'], package['version'], package['source'])
            else:
                key = (package['name'],)
            entry.add((key, package.get('checksum'), dependencies))
            for dependency in dependencies:
                reverse.setdefault(dependency.split(' ')[0], set()).add(package['name'])
        graphs.append(reverse)
        entries.append(entry)
    changed = {key[0] for key, _, _ in entries[0] ^ entries[1]}
    reached = set(changed)
    for reverse in graphs:
        pending = list(changed)
        while pending:
            for dependent in reverse.get(pending.pop(), ()):
                if dependent not in reached:
                    reached.add(dependent)
                    pending.append(dependent)
    return reached & names


@functools.cache
def layout_references(root: Path) -> set[str]:
    """Files named by the tables for validation, beyond their owning crates."""
    references = {'crates/cadmpeg-registry/docs/dialects.toml'}

    def collect(value):
        if isinstance(value, dict):
            for key, child in value.items():
                if key in {'spec', 'path', 'parsed_by'}:
                    references.update([child] if isinstance(child, str) else child)
                else:
                    collect(child)
        elif isinstance(value, list):
            for child in value:
                collect(child)

    for table in (root / 'docs/layouts').glob('*.toml'):
        collect(tomllib.loads(table.read_text()))
    return references


def corpus_fixture_owner(path: str) -> str | None:
    """Return the owning codec crate for a native fixture path under `corpus/`, or None."""
    name = PurePosixPath(path).name
    if name.startswith('author_') and name.endswith('.py'):
        return None
    suffix = PurePosixPath(path).suffix.lower()
    for prefix, crate, extensions in CORPUS_CODEC_DIRS:
        if path.startswith(prefix) and suffix in extensions:
            return crate
    return None


def manifest_format_crates(root: Path, names: set[str]) -> dict[str, frozenset[str]]:
    """Map `cadmpeg-registry` feature names to the codec crates they enable."""
    manifest = root / 'crates/cadmpeg-registry/Cargo.toml'
    if not manifest.is_file():
        return {}
    features = tomllib.loads(manifest.read_text()).get('features', {})
    cache: dict[str, frozenset[str] | None] = {}

    def resolve(feature: str, visiting: set[str]) -> frozenset[str] | None:
        if feature in cache:
            return cache[feature]
        if feature in visiting or feature == 'default' or feature not in features:
            return None
        visiting.add(feature)
        crates: set[str] = set()
        for entry in features[feature]:
            if entry.startswith('_'):
                continue  # What the descriptor code needs, not a format.
            if entry.startswith('dep:'):
                crate = entry.removeprefix('dep:')
                if crate not in names or not crate.startswith('cadmpeg-codec-'):
                    visiting.remove(feature)
                    cache[feature] = None
                    return None
                crates.add(crate)
            else:
                nested = resolve(entry, visiting)
                if nested is None:
                    visiting.remove(feature)
                    cache[feature] = None
                    return None
                crates |= nested
        visiting.remove(feature)
        resolved = frozenset(crates) if crates else None
        cache[feature] = resolved
        return resolved

    resolved_map: dict[str, frozenset[str]] = {}
    for feature in features:
        if feature == 'default':
            continue
        crates = resolve(feature, set())
        if crates is not None:
            resolved_map[feature] = crates
    return resolved_map


def _index_manifest_rows(text: str) -> dict[str, dict] | None:
    try:
        data = tomllib.loads(text)
    except tomllib.TOMLDecodeError:
        return None
    if set(data) - {'file'}:
        return None
    rows = data.get('file')
    if not isinstance(rows, list):
        return None
    indexed: dict[str, dict] = {}
    for row in rows:
        if not isinstance(row, dict):
            return None
        filename = row.get('filename')
        fmt = row.get('format')
        if not isinstance(filename, str) or not filename or not isinstance(fmt, str) or not fmt:
            return None
        if filename in indexed:
            return None
        indexed[filename] = row
    return indexed


def diff_corpus_manifest(old_text: str | None, new_text: str,
                         format_crates: dict[str, frozenset[str]]) -> set[str] | None:
    """Return codec crates for rows added to `corpus/manifest.toml`, or None to fail closed."""
    if old_text is None:
        return None
    old_rows = _index_manifest_rows(old_text)
    new_rows = _index_manifest_rows(new_text)
    if old_rows is None or new_rows is None:
        return None
    for filename, old_row in old_rows.items():
        if filename not in new_rows or new_rows[filename] != old_row:
            return None
    added = [row for filename, row in new_rows.items() if filename not in old_rows]
    if not added:
        return None
    owners: set[str] = set()
    for row in added:
        crates = format_crates.get(row['format'])
        if not crates:
            return None
        owners |= crates
    return owners


def parse_name_status(output: str) -> dict[str, str]:
    """Parse `git diff --name-status -z` output into `{path: status}`."""
    fields = output.split('\0')
    if fields and fields[-1] == '':
        fields.pop()
    statuses: dict[str, str] = {}
    index = 0
    while index < len(fields):
        status = fields[index]
        index += 1
        if status.startswith(('R', 'C')):
            if index + 1 >= len(fields):
                break
            statuses[fields[index]] = status
            statuses[fields[index + 1]] = status
            index += 2
        else:
            if index >= len(fields):
                break
            statuses[fields[index]] = status
            index += 1
    return statuses


def _manifest_excludes(text: str | None) -> tuple[str, ...] | None:
    if text is None:
        return None
    try:
        data = tomllib.loads(text)
    except tomllib.TOMLDecodeError:
        return None
    raw = data.get('package', {}).get('exclude', [])
    if not isinstance(raw, list) or not all(isinstance(item, str) for item in raw):
        return None
    return tuple(raw)


def select(root: Path, paths: list[str], *, full: bool = False,
           base_lock: str | None = None, base_manifest: str | None = None,
           base_manifests: dict[str, str | None] | None = None,
           statuses: dict[str, str] | None = None,
           cache_writer: bool = False, tested: bool = False) -> dict:
    manifest = tomllib.loads((root / 'Cargo.toml').read_text())
    excluded = {directory for pattern in manifest['workspace'].get('exclude', [])
                for directory in root.glob(pattern)}
    members = {}
    for pattern in manifest['workspace']['members']:
        for directory in root.glob(pattern):
            if directory in excluded:
                continue
            package = tomllib.loads((directory / 'Cargo.toml').read_text())
            members[directory.relative_to(root).as_posix()] = package
    names = {package['package']['name'] for package in members.values()}
    read_by = readers(root, tuple(sorted((directory, package['package']['name'])
                                         for directory, package in members.items())))
    reverse = {name: set() for name in names}
    required = {name: set() for name in names}
    for package in members.values():
        tables = [package]
        tables.extend(package.get('target', {}).values())
        for table in tables:
            for kind in ('dependencies', 'dev-dependencies', 'build-dependencies'):
                for alias, dependency in table.get(kind, {}).items():
                    optional = isinstance(dependency, dict) and dependency.get('optional', False)
                    if isinstance(dependency, dict) and dependency.get('workspace'):
                        dependency = manifest['workspace']['dependencies'][alias]
                    name = dependency.get('package', alias) if isinstance(dependency, dict) else alias
                    if name in names:
                        reverse[name].add(package['package']['name'])
                        if not optional:
                            required[package['package']['name']].add(name)
    fuzz_manifest = root / 'crates/cadmpeg-fuzz/Cargo.toml'
    fuzz_dependencies = (tomllib.loads(fuzz_manifest.read_text()).get('dependencies', {})
                         if fuzz_manifest.exists() else {})
    fuzz_inputs = {dependency.get('package', alias) if isinstance(dependency, dict) else alias
                   for alias, dependency in fuzz_dependencies.items()} & names
    if cache_writer and any(is_cache_key_input(path) for path in paths):
        full = True
    elif tested:
        return {'packages': [], 'rust': False, 'fuzz': False,
                **dict.fromkeys(SINGLE_CODEC_GATES, False), 'schema': False,
                'iges': False, 'inventor_cli': False, 'layout': False, 'codec_scope': [],
                'test_shards': [], 'prose_only': False,
                'full': False, 'static': False, 'audit': False,
                'package_check': False, 'package_verify': False}
    generator = root / 'crates/cadmpeg-layout-tables/tests/layout_tables/generate.rs'
    layout_sources = tuple(f'{path.rsplit("/", 1)[0]}/' for path in re.findall(
        r'\("\w+",\s*"(crates/[^"]+/src/layout\.rs)"\)',
        generator.read_text() if generator.exists() else ''))
    layout_files = layout_references(root)
    format_crates = manifest_format_crates(root, names)
    corpus_owners: set[str] = set()
    affected = set()
    tested_only = set()
    layout = False
    fuzz = False
    audit = full
    package_verify = False
    for path in paths:
        if path in STATIC_ONLY or (path.startswith('corpus/') and PurePosixPath(path).name == 'README.md'):
            continue
        if path == 'corpus/manifest.toml':
            manifest_path = root / path
            try:
                manifest_text = manifest_path.read_text() if manifest_path.is_file() else None
            except (OSError, UnicodeDecodeError):
                manifest_text = None
            added_codecs = (
                diff_corpus_manifest(base_manifest, manifest_text, format_crates)
                if manifest_text is not None else None
            )
            if added_codecs is None:
                full = True
            else:
                corpus_owners |= added_codecs
                affected |= added_codecs
            continue
        if path.startswith('corpus/'):
            owner = corpus_fixture_owner(path)
            if owner is not None and owner in names and statuses is not None and statuses.get(path) == 'A':
                corpus_owners.add(owner)
                affected.add(owner)
            else:
                full = True
            continue
        if (path in layout_files or path.startswith(LAYOUT_TABLE_INPUTS + LAYOUT_TEST_INPUTS)
                or (path.endswith('.rs') and path.startswith(layout_sources))):
            layout = True
        for prefix in (path, *(parent.as_posix() for parent in PurePosixPath(path).parents)):
            tested_only |= read_by.get(prefix, frozenset())
        if path.startswith('crates/cadmpeg-fuzz/'):
            fuzz = True
            continue
        if path == 'Cargo.lock' and base_lock is not None:
            audit = True
            affected |= lock_dependents(base_lock, (root / 'Cargo.lock').read_text(), names)
            continue
        if re.fullmatch(r'crates/cadmpeg-codec-[^/]+/README\.md', path):
            continue
        if Path(path).name in {'Cargo.toml', 'Cargo.lock'}:
            # Feature unification can change crates outside the dependency closure.
            audit = True
            full = True
            if re.fullmatch(r'crates/[^/]+/Cargo\.toml', path):
                manifest_path = root / path
                new_text = manifest_path.read_text() if manifest_path.is_file() else None
                new_excludes = _manifest_excludes(new_text)
                if base_manifests is None or path not in base_manifests:
                    package_verify = True
                else:
                    old_text = base_manifests[path]
                    old_excludes = _manifest_excludes(old_text)
                    if old_text is None:
                        package_verify = package_verify or bool(new_excludes)
                    elif old_excludes is None or new_excludes is None or old_excludes != new_excludes:
                        package_verify = True
            continue
        owner = next((directory for directory in sorted(members, key=len, reverse=True)
                      if path.startswith(directory + '/')), None)
        if owner:
            affected.add(members[owner]['package']['name'])
        elif path in EMBEDDED_ONLY:
            continue
        elif path.startswith(LAYOUT_TABLE_INPUTS):
            layout = True
        elif path in {'scripts/inventor-evidence.py', 'scripts/test_inventor_evidence.py'}:
            affected.add('cadmpeg-codec-inventor')
        elif path == 'scripts/verify-iges-bounded.py':
            affected.add('cadmpeg-codec-iges')
        elif ((path.startswith('scripts/') and Path(path).name in PYTHON_ONLY)
              or PREFLIGHT_TOOL.fullmatch(path)):
            if path == 'scripts/check-crate-package.py':
                package_verify = True
            # These programs have their own tests and the complete static gate.
            continue
        elif path.startswith('docs/') and path.count('/') == 1 and path.endswith('.md'):
            continue
        elif path.startswith('changelog.d/') and path.count('/') == 1 and path.endswith('.md'):
            continue
        elif (path.startswith('.github/workflows/')
              and path != '.github/workflows/ci.yml'
              and not ci_calls_workflows(root)):
            continue
        else:
            # Manifests, configuration, workflows, documentation, fixtures and
            # unclassified generators can affect multiple crates or test inputs.
            full = True
    if corpus_owners and not full:
        corpus_closure = set(corpus_owners)
        pending = list(corpus_closure)
        while pending:
            for dependent in reverse.get(pending.pop(), ()):
                if dependent not in corpus_closure:
                    corpus_closure.add(dependent)
                    pending.append(dependent)
        families = {family for name in corpus_closure
                    if (family := ci_codec_families.crate_family(name)) is not None}
        if len(families) != 1:
            full = True
    if full:
        affected = names.copy()
        fuzz = True
    changed = set(affected)
    affected |= tested_only
    cli_changed = bool(changed & {'cadmpeg', 'cadmpeg-registry'})
    pending = list(affected)
    while pending:
        for dependent in reverse[pending.pop()]:
            if dependent not in affected:
                affected.add(dependent)
                pending.append(dependent)
    gates = {}
    for output, codec in SINGLE_CODEC_GATES.items():
        inputs = {'cadmpeg', codec}
        pending = list(inputs)
        while pending:
            for dependency in required.get(pending.pop(), ()):
                if dependency not in inputs:
                    inputs.add(dependency)
                    pending.append(dependency)
        gates[output] = bool(changed & inputs)
    codec_scope = sorted({family for name in affected
                          if (family := ci_codec_families.crate_family(name)) is not None}) if (
        changed and not full and not fuzz
        and all(ci_codec_families.crate_family(name) is not None for name in changed)
        and all(ci_codec_families.crate_family(name) is not None for name in affected & fuzz_inputs)) else []
    if len(codec_scope) == 1:
        affected |= {crate for crate in ci_codec_families.family_crates(codec_scope[0]) if crate in names}
    if any(GOLDEN_DOCUMENT.fullmatch(path) for path in paths):
        affected |= {'cadmpeg-test-support'} & names
    package_checker_changed = any(
        path in {'scripts/check-crate-package.py', 'scripts/test_check_crate_package.py'}
        for path in paths
    )
    rust = full or bool(affected)
    return {
        'packages': sorted(affected),
        'rust': rust,
        'fuzz': fuzz or bool(affected & fuzz_inputs),
        'codec_scope': codec_scope,
        # The stable test jobs, by `CI_TEST_SHARD` of ci_cargo.py. Two runners
        # compile the F3D library and its test harness at the same time; other
        # single-codec PRs run in one `workspace` shard.
        'test_shards': ['codec', 'CLI'] if codec_scope == ['f3d'] else ['workspace'],
        **gates,
        'schema': full or bool(affected & {'cadmpeg-core', 'cadmpeg-ir', 'cadmpeg-asm'}),
        'iges': full or 'cadmpeg-codec-iges' in affected or cli_changed,
        'inventor_cli': full or 'cadmpeg-codec-inventor' in affected or cli_changed,
        # The stable test jobs run the layout test whenever they select the crate.
        'layout': layout and 'cadmpeg-layout-tables' not in affected and not full,
        'prose_only': bool(paths) and not full and all(
            path == 'README.md' or re.fullmatch(r'crates/cadmpeg-codec-[^/]+/README\.md', path)
            or path.startswith(LAYOUT_TABLE_INPUTS) for path in paths),
        'full': full,
        'static': True,
        'audit': audit or full,
        'package_check': rust or package_checker_changed,
        'package_verify': package_verify,
    }


def base_file_text(base: str, path: str) -> str | None:
    result = subprocess.run(['git', 'show', f'{base}:{path}'], capture_output=True)
    return result.stdout.decode() if result.returncode == 0 else None


def base_lock_text(base: str) -> str | None:
    return base_file_text(base, 'Cargo.lock')


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--base')
    parser.add_argument('--full', action='store_true')
    parser.add_argument('--cache-writer', action='store_true')
    parser.add_argument('--tested', action='store_true')
    parser.add_argument('--github-output', type=Path)
    args = parser.parse_args()
    paths = []
    statuses: dict[str, str] | None = None
    base_lock = None
    base_manifest = None
    base_manifests: dict[str, str | None] | None = None
    if args.base:
        result = subprocess.run(['git', 'diff', '--no-renames', '--name-status', '-z', args.base, 'HEAD'],
                                check=True, capture_output=True)
        statuses = parse_name_status(result.stdout.decode())
        paths = list(statuses)
        base_lock = base_lock_text(args.base)
        if 'corpus/manifest.toml' in statuses:
            base_manifest = base_file_text(args.base, 'corpus/manifest.toml')
        crate_manifests = [path for path in statuses if re.fullmatch(r'crates/[^/]+/Cargo\.toml', path)]
        if crate_manifests:
            base_manifests = {path: base_file_text(args.base, path) for path in crate_manifests}
    scope = select(Path(__file__).resolve().parent.parent, paths, full=args.full,
                   base_lock=base_lock, base_manifest=base_manifest,
                   base_manifests=base_manifests, statuses=statuses,
                   cache_writer=args.cache_writer, tested=args.tested)
    print(json.dumps(scope, sort_keys=True))
    if args.github_output:
        with args.github_output.open('a') as output:
            for key, value in scope.items():
                output.write(f'{key}={json.dumps(value, separators=(",", ":"))}\n')
    return 0


if __name__ == '__main__':
    raise SystemExit(main())
