#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Reuse the workspace crates below a codec between CI runs.

`crate-saves.yml` builds them on `main` with only the files that `key` hashes
present, and saves them under that key. A pull request that changes one of the
codecs computes the same hash, and an equal key means equal files. A checkout
makes every file new, so `restore` gives those files an old mtime, and Cargo
then takes the saved crates as fresh. Every run compiles the packages under
test, and no save holds them.
"""

import hashlib
import json
import os
import re
import shutil
import subprocess
import sys
from pathlib import Path

try:
    from . import ci_cargo, ci_codec_families, format_manifests
except ImportError:
    import ci_cargo
    import ci_codec_families
    import format_manifests

# What the build reads outside the directories of the upstream crates.
SHARED = ('.cargo/config.toml', '.gitattributes', 'Cargo.lock', 'Cargo.toml', 'crates/*/Cargo.toml',
          'crates/cadmpeg-registry/docs/dialects.toml', 'rust-toolchain.toml',
          # Cargo does not see what the rustc wrapper does to a unit's arguments.
          'scripts/ci_cargo.py', 'scripts/ci_codec_families.py',
          'scripts/ci_crate_reuse.py', 'scripts/ci_rustc_lock.py', 'scripts/format_manifests.py')
# `usd` is always under test, and `step` is upstream of other codecs.
CODECS = tuple(sorted(held.crate.removeprefix('cadmpeg-codec-') for held in format_manifests.formats()
                      if held.id not in ('step', 'usd')))
# Both build loops span every shared non-codec upstream crate with identical
# features across all CODECS.
BUILD_CODECS = ('f3d', 'sldprt')


def under_test() -> set[str]:
    """Return every package compiled fresh outside the shared upstream save."""
    return {
        'cadmpeg', 'cadmpeg-registry', 'cadmpeg-codec-usd',
        *(crate for codec in CODECS for crate in ci_codec_families.family_crates(codec)),
    }


# Include `cadmpeg-codec-usd` unconditionally so `freecad`'s dependency on it
# does not enter `upstream()` and invalidate saves for unrelated codecs.
UNDER_TEST = under_test()
DEBUG = Path('target/debug')
OLD = 946684800  # 2000-01-01


def output(*argv: str) -> str:
    return subprocess.run(argv, check=True, stdout=subprocess.PIPE, text=True).stdout


def selection(codec: str) -> list[str]:
    """Return the packages that ci_scope.py selects for a change to one codec."""
    return sorted({'cadmpeg', *ci_codec_families.family_crates(codec), 'cadmpeg-registry'})


def upstream() -> set[str]:
    """Return the directories of the workspace crates that the codecs' test jobs build and do not test."""
    excluded = under_test()
    tree = ''.join(output(*ci_cargo.command(
        ['tree', '--edges', 'normal,build,dev', '--prefix', 'none', '--format', '{p}'],
        selection(codec), codecs=[codec])) for codec in BUILD_CODECS)
    crates = re.findall(r'^(\S+) v\S+ (?:\(proc-macro\) )?\((/[^)]+)\)', tree, re.M)
    return {os.path.relpath(path) for name, path in crates if name not in excluded}


def keyed() -> dict[str, str]:
    """Map each file that the upstream crates are built from to its Git mode and object."""
    entries = output('git', 'ls-files', '--stage', '-z', '--', *SHARED, *sorted(upstream())).split('\0')[:-1]
    return {path: state for state, path in (entry.split('\t', 1) for entry in entries)}


def key() -> None:
    """Print the key as a step output, or nothing unless CI selects one eligible codec."""
    if 'CI_CODEC_FEATURES' in os.environ:
        selected = json.loads(os.environ['CI_CODEC_FEATURES'] or '[]')
        if not (len(selected) == 1 and selected[0] in CODECS):
            return
    environment = sorted((name, value) for name, value in os.environ.items()
                         if name == 'ImageOS' or name.startswith('CARGO_PROFILE_'))
    print('key=crates-' + hashlib.sha256(json.dumps([environment, keyed()]).encode()).hexdigest()[:32])


def isolate() -> None:
    """Delete every tracked file outside the key, and put an empty stub in place of each deleted target.

    A build that needs a deleted file fails, so a save cannot depend on a file outside its key.
    """
    crates, keep = upstream(), keyed()
    stubs = []
    for package in json.loads(output('cargo', 'metadata', '--no-deps', '--format-version', '1'))['packages']:
        kinds = [(Path(target['src_path']), target['kind']) for target in package['targets']]
        if os.path.relpath(Path(package['manifest_path']).parent) not in crates:
            stubs += kinds
        elif any('custom-build' in kind for _, kind in kinds):
            raise SystemExit(f"{package['name']} has a build script, which can read what the key does not hold.")
    for file in output('git', 'ls-files', '-z').split('\0')[:-1]:
        if file not in keep:
            os.unlink(file)
    for path, kind in stubs:
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text('//! Stub.\n' + ('' if 'lib' in kind else 'fn main() {}\n'))


def prune() -> None:
    """Delete the units that no save may hold: the packages under test, and every test harness.

    CI_RUSTC_EMPTY_HARNESS gives a harness without tests the unit hash of the real one.
    """
    excluded = under_test()
    for unit in [*DEBUG.glob('.fingerprint/*'), *DEBUG.glob('build/*')]:
        if unit.name[:-17] in excluded or any(unit.glob('test-*')):
            shutil.rmtree(unit)
            for artifact in DEBUG.glob(f'deps/*-{unit.name[-16:]}*'):
                artifact.unlink()


def build() -> None:
    isolate()
    for codec in BUILD_CODECS:
        # The Cargo command of the CLI shard in ci_cargo.py, so that both build the same units.
        subprocess.run([sys.executable, 'scripts/ci_cargo.py', 'test', '--no-run', '--bins', '--tests'], check=True,
                       env={**os.environ, 'CI_PACKAGES': json.dumps(selection(codec)),
                            'CI_CODEC_FEATURES': json.dumps([codec])})
    prune()


def restore() -> None:
    for file in keyed():
        os.utime(file, (OLD, OLD), follow_symlinks=False)


if __name__ == '__main__':
    {'key': key, 'build': build, 'restore': restore}[sys.argv[1]]()
