#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Tests for `scripts/migrate-f3d-native-crate.py`."""

from __future__ import annotations

import importlib.util
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

SCRIPT = Path(__file__).with_name('migrate-f3d-native-crate.py')
SPEC = importlib.util.spec_from_file_location('migrate_f3d_native_crate', SCRIPT)
assert SPEC is not None and SPEC.loader is not None
MOD = importlib.util.module_from_spec(SPEC)
sys.modules[SPEC.name] = MOD
SPEC.loader.exec_module(MOD)


def git(cwd: Path, *args: str, check: bool = True) -> subprocess.CompletedProcess[str]:
    return subprocess.run(
        ['git', '-c', 'user.name=test', '-c', 'user.email=test@example.com', '-c', 'commit.gpgsign=false', *args],
        cwd=cwd,
        text=True,
        capture_output=True,
        check=check,
    )


def write(root: Path, rel: str, text: str) -> Path:
    path = root / rel
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(text, encoding='utf-8')
    return path


class MigrateF3dNativeCrateTests(unittest.TestCase):
    def test_visibility_promotion_preserves_private_and_test_mods_and_promotes_scoped_sequential(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            git(root, 'init', '-b', 'main')
            write(
                root,
                'crates/cadmpeg-f3d-native/src/lib.rs',
                '#[doc(hidden)]\npub mod records;\n#[doc(hidden)]\npub mod scoped;\nmod layout;\n',
            )
            write(
                root,
                'crates/cadmpeg-f3d-native/src/records.rs',
                'pub(crate) mod child;\nmod priv_mod;\n#[cfg(test)]\npub(crate) mod test_support;\n'
                'pub(crate) fn alpha() {}\npub(super) fn beta() {}\n'
                '// pub(crate) comment stays untouched\n'
                'const S: &str = "pub(crate) string stays untouched";\n'
                '#[cfg(test)]\nmod tests { pub(crate) fn helper() {} }\n',
            )
            write(
                root,
                'crates/cadmpeg-f3d-native/src/records/child.rs',
                'pub(crate) struct Item;\npub(super) fn local() {}\n',
            )
            write(
                root,
                'crates/cadmpeg-f3d-native/src/records/priv_mod.rs',
                'pub(crate) struct Hidden;\npub(super) fn keep() {}\n',
            )
            write(
                root,
                'crates/cadmpeg-f3d-native/src/records/test_support.rs',
                'pub(crate) fn mk() {}\n',
            )
            write(
                root,
                'crates/cadmpeg-f3d-native/src/scoped.rs',
                'pub(crate) use sequential::scope;\n'
                '#[cfg(all(target_arch = "wasm32", target_os = "unknown"))]\n'
                'mod sequential {\n'
                '    pub(crate) struct Scope;\n'
                '    pub(crate) fn scope() {}\n'
                '}\n',
            )
            git(root, 'add', '.')
            git(root, 'commit', '-m', 'init')

            self.assertEqual(MOD.main(['--root', str(root), '--check']), 1)
            self.assertEqual(MOD.main(['--root', str(root)]), 0)
            self.assertEqual(MOD.main(['--root', str(root), '--check']), 0)
            # Idempotent rerun
            self.assertEqual(MOD.main(['--root', str(root)]), 0)

            records = (root / 'crates/cadmpeg-f3d-native/src/records.rs').read_text(encoding='utf-8')
            self.assertIn('pub mod child;', records)
            self.assertIn('mod priv_mod;', records)
            self.assertIn('pub(crate) mod test_support;', records)
            self.assertIn('pub fn alpha() {}', records)
            self.assertIn('pub(super) fn beta() {}', records)
            self.assertIn('// pub(crate) comment stays untouched', records)
            self.assertIn('"pub(crate) string stays untouched"', records)
            self.assertIn('mod tests { pub(crate) fn helper() {} }', records)

            child = (root / 'crates/cadmpeg-f3d-native/src/records/child.rs').read_text(encoding='utf-8')
            self.assertIn('pub struct Item;', child)
            self.assertIn('pub(super) fn local() {}', child)

            priv_mod = (root / 'crates/cadmpeg-f3d-native/src/records/priv_mod.rs').read_text(encoding='utf-8')
            self.assertIn('pub(crate) struct Hidden;', priv_mod)
            self.assertIn('pub(super) fn keep() {}', priv_mod)

            test_support = (root / 'crates/cadmpeg-f3d-native/src/records/test_support.rs').read_text(encoding='utf-8')
            self.assertIn('pub(crate) fn mk() {}', test_support)

            scoped = (root / 'crates/cadmpeg-f3d-native/src/scoped.rs').read_text(encoding='utf-8')
            self.assertIn('pub use sequential::scope;', scoped)
            self.assertIn('pub mod sequential {', scoped)
            self.assertIn('pub struct Scope;', scoped)
            self.assertIn('pub fn scope() {}', scoped)

    def test_additive_merge_relocates_modified_and_new_files_via_stages(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            git(root, 'init', '-b', 'base')
            write(root, 'crates/cadmpeg-f3d-native/src/lib.rs', '#[doc(hidden)]\npub mod records;\n')
            write(
                root,
                'crates/cadmpeg-codec-f3d/src/records/sample.rs',
                'line 1\nline 2\nline 3\nline 4\npub(crate) fn old_fn() {}\n',
            )
            git(root, 'add', '.')
            git(root, 'commit', '-m', 'base')

            # Split branch moves sample.rs and changes line 1 + promotes visibility.
            git(root, 'checkout', '-b', 'split')
            write(
                root,
                'crates/cadmpeg-f3d-native/src/records.rs',
                'pub mod sample;\n',
            )
            write(
                root,
                'crates/cadmpeg-f3d-native/src/records/sample.rs',
                'line 1 moved\nline 2\nline 3\nline 4\npub fn old_fn() {}\n',
            )
            git(root, 'rm', 'crates/cadmpeg-codec-f3d/src/records/sample.rs')
            git(root, 'add', '.')
            git(root, 'commit', '-m', 'split')

            # Open PR branch edits line 4 of old path and adds a brand-new file under old prefix.
            git(root, 'checkout', '-b', 'feature', 'base')
            write(
                root,
                'crates/cadmpeg-codec-f3d/src/records/sample.rs',
                'line 1\nline 2\nline 3\nline 4 feature\npub(crate) fn old_fn() {}\n',
            )
            write(
                root,
                'crates/cadmpeg-codec-f3d/src/records/brand_new.rs',
                'pub(crate) fn added() {}\n',
            )
            git(root, 'add', '.')
            git(root, 'commit', '-m', 'feature')

            merge = git(root, 'merge', '--no-commit', 'split', check=False)
            self.assertNotEqual(merge.returncode, 0)

            self.assertEqual(MOD.main(['--root', str(root), '--check']), 1)
            self.assertEqual(MOD.main(['--root', str(root)]), 0)
            self.assertEqual(MOD.main(['--root', str(root), '--check']), 0)

            self.assertFalse((root / 'crates/cadmpeg-codec-f3d/src/records/sample.rs').exists())
            self.assertFalse((root / 'crates/cadmpeg-codec-f3d/src/records/brand_new.rs').exists())
            merged = (root / 'crates/cadmpeg-f3d-native/src/records/sample.rs').read_text(encoding='utf-8')
            self.assertIn('line 1 moved', merged)
            self.assertIn('line 4 feature', merged)
            self.assertIn('pub fn old_fn() {}', merged)
            self.assertTrue((root / 'crates/cadmpeg-f3d-native/src/records/brand_new.rs').is_file())
            unmerged = git(root, 'ls-files', '-u').stdout.strip()
            self.assertEqual(unmerged, '')

    def test_refuses_collision_with_different_contents(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            git(root, 'init', '-b', 'main')
            write(root, 'crates/cadmpeg-f3d-native/src/lib.rs', '#[doc(hidden)]\npub mod records;\n')
            write(root, 'crates/cadmpeg-codec-f3d/src/records/dup.rs', 'old\n')
            write(root, 'crates/cadmpeg-f3d-native/src/records/dup.rs', 'new\n')
            git(root, 'add', '.')
            git(root, 'commit', '-m', 'init')

            self.assertEqual(MOD.main(['--root', str(root)]), 1)
            self.assertEqual((root / 'crates/cadmpeg-f3d-native/src/records/dup.rs').read_text(), 'new\n')
            self.assertEqual((root / 'crates/cadmpeg-codec-f3d/src/records/dup.rs').read_text(), 'old\n')


if __name__ == '__main__':
    unittest.main()
