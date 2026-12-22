#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Reuse the workspace crates below one codec between CI runs.

`crate-saves.yml` builds them on `main` with only the files that `key` hashes
present, and saves them under that key. A pull request that changes the codec
computes its own key, and an equal key means equal files. A checkout makes every
file new, so `restore` gives those files an old mtime, and Cargo then takes the
saved crates as fresh.

CI_PACKAGES names the packages under test, as in `ci_cargo.py`. Every run
compiles them, and no save holds them. Cargo unifies features over the selected
packages, so a save serves only the selection that made it.
"""

import hashlib
import json
import os
import re
import shutil
import subprocess
import sys
from pathlib import Path

import ci_cargo

# What the build reads outside the directories of the upstream crates.
SHARED = ('.cargo/config.toml', '.gitattributes', 'Cargo.lock', 'Cargo.toml', 'crates/*/Cargo.toml',
          'crates/cadmpeg-registry/docs/dialects.toml', 'rust-toolchain.toml',
          # Cargo does not see what the rustc wrapper does to a unit's arguments.
          'scripts/ci_cargo.py', 'scripts/ci_crate_reuse.py', 'scripts/ci_rustc_lock.py')
DEBUG = Path('target/debug')
OLD = 946684800  # 2000-01-01


def output(*argv: str) -> str:
    return subprocess.run(argv, check=True, stdout=subprocess.PIPE, text=True).stdout


def selected() -> tuple[list[str], list[str]]:
    return json.loads(os.environ['CI_PACKAGES']), json.loads(os.environ['CI_CODEC_FEATURES'])


def upstream() -> set[str]:
    """Return the directories of the workspace crates that the selection builds and does not test."""
    packages, codecs = selected()
    tree = output(*ci_cargo.command(
        ['tree', '--edges', 'normal,build,dev', '--prefix', 'none', '--format', '{p}'], packages, codecs=codecs))
    crates = re.findall(r'^(\S+) v\S+ (?:\(proc-macro\) )?\((/[^)]+)\)', tree, re.M)
    return {os.path.relpath(path) for name, path in crates if name not in packages}


def keyed() -> dict[str, str]:
    """Map each file that the upstream crates are built from to its Git mode and object."""
    entries = output('git', 'ls-files', '--stage', '-z', '--', *SHARED, *sorted(upstream())).split('\0')[:-1]
    return {path: state for state, path in (entry.split('\t', 1) for entry in entries)}


def key() -> str:
    packages, codecs = selected()
    [codec] = codecs
    environment = sorted((name, value) for name, value in os.environ.items()
                         if name == 'ImageOS' or name.startswith('CARGO_PROFILE_'))
    state = json.dumps([packages, environment, keyed()])
    return f'crates-{codec}-{hashlib.sha256(state.encode()).hexdigest()[:32]}'


def isolate() -> None:
    """Delete every tracked file outside the key, and put an empty stub at each target this removes.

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


def forbidden() -> list[Path]:
    """Return the units that no save may hold: the packages under test, and every test harness.

    CI_RUSTC_EMPTY_HARNESS gives a harness without tests the unit hash of the real one.
    """
    return [unit for unit in [*DEBUG.glob('.fingerprint/*'), *DEBUG.glob('build/*')]
            if unit.name[:-17] in selected()[0] or any(unit.glob('test-*'))]


def prune() -> None:
    for unit in forbidden():
        shutil.rmtree(unit)
        for artifact in DEBUG.glob(f'deps/*-{unit.name[-16:]}*'):
            artifact.unlink()


def restore() -> None:
    if held := forbidden():
        print(f'::warning::Not using a save that holds {", ".join(unit.name for unit in held)}.')
        shutil.rmtree(DEBUG)
        return
    for file in keyed():
        os.utime(file, (OLD, OLD))


if __name__ == '__main__':
    {'key': lambda: print(f'key={key()}'), 'isolate': isolate, 'prune': prune, 'restore': restore}[sys.argv[1]]()
