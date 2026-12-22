# SPDX-License-Identifier: Apache-2.0
import contextlib
import io
import json
import os
import re
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).parent))
import ci_crate_reuse as reuse
import ci_scope

ROOT = Path(__file__).resolve().parent.parent
FILES = {
    'Cargo.toml': '[workspace]\nresolver = "2"\nmembers = ["crates/*"]\n',
    'README.md': 'Read by no build.\n',
    'crates/low/Cargo.toml': '[package]\nname = "low"\nversion = "0.1.0"\n',
    'crates/low/src/lib.rs': '//! Low.\n',
    'crates/cadmpeg-codec-f3d/Cargo.toml':
        '[package]\nname = "cadmpeg-codec-f3d"\nversion = "0.1.0"\n[dependencies]\nlow = { path = "../low" }\n',
    'crates/cadmpeg-codec-f3d/src/lib.rs': '//! Codec.\npub use low;\n',
}


class ReuseTests(unittest.TestCase):
    """Each test runs in a workspace whose codec depends on the crate `low`."""

    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.enterContext(contextlib.chdir(directory.name))
        self.enterContext(patch.dict(os.environ, {'CI_PACKAGES': '["cadmpeg-codec-f3d"]',
                                                  'CI_CODEC_FEATURES': '["f3d"]'}))
        subprocess.run(['git', 'init', '-q'], check=True)
        for path, text in FILES.items():
            self.write(path, text)

    def write(self, path: str, text: str) -> None:
        Path(path).parent.mkdir(parents=True, exist_ok=True)
        Path(path).write_text(text)
        subprocess.run(['git', 'add', path], check=True)

    def unit(self, name: str, kind: str) -> list[Path]:
        """Write the fingerprint and the artifact of one unit as Cargo names them."""
        paths = [reuse.DEBUG / '.fingerprint' / name / f'{kind}-x', reuse.DEBUG / 'deps' / f'lib{name}.rlib']
        for path in paths:
            path.parent.mkdir(parents=True, exist_ok=True)
            path.touch()
        return paths

    def test_the_key_follows_every_input_of_the_crates_below_the_codec(self):
        before = reuse.key()
        self.assertTrue(before.startswith('crates-f3d-'))
        self.write('crates/cadmpeg-codec-f3d/src/lib.rs', '//! Changed.\n')
        self.write('README.md', 'Changed.\n')
        self.assertEqual(reuse.key(), before)
        for path in ('crates/low/src/lib.rs', 'crates/low/src/new.rs', 'crates/cadmpeg-codec-f3d/Cargo.toml'):
            with self.subTest(path=path):
                self.write(path, FILES.get(path, '') + '\n')
                self.assertNotEqual(reuse.key(), before)
                before = reuse.key()
        with patch.dict(os.environ, {'CARGO_PROFILE_DEV_DEBUG': '1'}):
            self.assertNotEqual(reuse.key(), before)

    def test_a_save_is_built_without_the_files_outside_its_key(self):
        reuse.isolate()
        self.assertEqual(Path('crates/low/src/lib.rs').read_text(), FILES['crates/low/src/lib.rs'])
        self.assertEqual(Path('crates/cadmpeg-codec-f3d/src/lib.rs').read_text(), '//! Stub.\n')
        self.assertFalse(Path('README.md').exists())

    def test_a_crate_with_a_build_script_is_not_saved(self):
        self.write('crates/low/build.rs', 'fn main() {}\n')
        with self.assertRaisesRegex(SystemExit, 'low has a build script'):
            reuse.isolate()

    def test_a_save_holds_no_harness_and_no_package_under_test(self):
        kept = self.unit('low-0123456789abcdef', 'lib')
        dropped = [*self.unit('low-1123456789abcdef', 'test-lib'),
                   *self.unit('cadmpeg-codec-f3d-2123456789abcdef', 'lib')]
        reuse.prune()
        self.assertEqual([path.exists() for path in kept], [True, True])
        self.assertEqual([path.exists() for path in dropped], [False] * 4)
        reuse.restore()
        old = {path for path in FILES if os.stat(path).st_mtime == reuse.OLD}
        self.assertEqual(old, set(FILES) - {'README.md', 'crates/cadmpeg-codec-f3d/src/lib.rs'})
        self.assertTrue(kept[0].exists())

    def test_a_save_that_holds_a_harness_is_refused(self):
        self.unit('low-0123456789abcdef', 'lib')
        self.unit('cadmpeg-codec-f3d-2123456789abcdef', 'test-lib')
        printed = io.StringIO()
        with contextlib.redirect_stdout(printed):
            reuse.restore()
        self.assertIn('cadmpeg-codec-f3d-2123456789abcdef', printed.getvalue())
        self.assertFalse(reuse.DEBUG.exists())
        self.assertNotIn(reuse.OLD, [os.stat(path).st_mtime for path in FILES])


class WorkflowTests(unittest.TestCase):
    """A difference between the two workflows gives every pull request a key or a cache that no save has."""

    def test_the_save_and_the_test_jobs_agree(self):
        save, ci = ((ROOT / '.github/workflows' / name).read_text() for name in ('crate-saves.yml', 'ci.yml'))
        for pattern in (r'^  CARGO_\w+: .*', r'^          path: \|\n(?: {12}target/debug/.*\n)+'):
            self.assertEqual(set(re.findall(pattern, save, re.M)), set(re.findall(pattern, ci, re.M)))
        packages = re.search(r"CI_PACKAGES: '(.*)'", save)[1]
        for codec in re.search(r'codec: \[(.*)\]', save)[1].split(', '):
            scope = ci_scope.select(ROOT, [f'crates/cadmpeg-codec-{codec}/src/lib.rs'])
            self.assertEqual(scope['codec_scope'], [codec])
            self.assertEqual(scope['packages'],
                             json.loads(packages.replace('${{ matrix.codec }}', codec)))

    def test_every_shared_input_exists(self):
        for path in reuse.SHARED:
            self.assertTrue(list(ROOT.glob(path)), path)


if __name__ == '__main__':
    unittest.main()
