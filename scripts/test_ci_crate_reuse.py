# SPDX-License-Identifier: Apache-2.0
import contextlib
import io
import os
import re
import subprocess
import sys
import tempfile
import tomllib
import unittest
from pathlib import Path
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).parent))
import ci_codec_families
import ci_crate_reuse as reuse
import ci_scope

ROOT = Path(__file__).resolve().parent.parent
MANIFEST = '[package]\nname = "{0}"\nversion = "0.1.0"\n[features]\nf3d = []\nsldprt = []\n[dependencies]\n'
CODEC = 'crates/cadmpeg-codec-f3d/src/lib.rs'
FILES = {
    'Cargo.toml': '[workspace]\nresolver = "2"\nmembers = ["crates/*"]\n',
    'README.md': 'Read by no build.\n',
    'crates/low/Cargo.toml': MANIFEST.format('low'),
    'crates/low/src/lib.rs': '//! Low.\n',
    **{f'crates/{name}/Cargo.toml': MANIFEST.format(name) + 'low = { path = "../low" }\n'
       for name in reuse.UNDER_TEST},
    **{f'crates/{name}/src/lib.rs': '//! Under test.\n' for name in reuse.UNDER_TEST},
}


class ReuseTests(unittest.TestCase):
    """Each test runs in a workspace where every package under test depends on the crate `low`."""

    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.enterContext(contextlib.chdir(directory.name))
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

    def printed(self, action, **environment: str) -> str:
        with patch.dict(os.environ, environment), contextlib.redirect_stdout(io.StringIO()) as out:
            action()
        return out.getvalue()

    def test_the_key_follows_every_input_of_the_crates_below_the_codecs(self):
        before = self.printed(reuse.key)
        self.assertRegex(before, r'^key=crates-[0-9a-f]{32}\n$')
        self.write(CODEC, '//! Changed.\n')
        self.write('README.md', 'Changed.\n')
        self.assertEqual(self.printed(reuse.key, CI_CODEC_FEATURES='["f3d"]'), before)
        self.assertEqual(self.printed(reuse.key, CI_CODEC_FEATURES='["creo"]'), before)
        self.assertNotEqual(self.printed(reuse.key, CARGO_PROFILE_DEV_DEBUG='7'), before)
        for path in ('crates/low/src/lib.rs', 'crates/low/src/new.rs', 'crates/cadmpeg-codec-f3d/Cargo.toml'):
            with self.subTest(path=path):
                self.write(path, FILES.get(path, '') + '\n')
                after = self.printed(reuse.key)
                self.assertNotEqual(after, before)
                before = after

    def test_a_codec_without_a_save_gets_no_key(self):
        for value in ('[]', '', '["step"]', '["usd"]', '["f3d","sldprt"]'):
            with self.subTest(CI_CODEC_FEATURES=value):
                self.assertEqual(self.printed(reuse.key, CI_CODEC_FEATURES=value), '')

    def test_a_save_is_built_without_the_files_outside_its_key(self):
        reuse.isolate()
        self.assertEqual(Path('crates/low/src/lib.rs').read_text(), FILES['crates/low/src/lib.rs'])
        self.assertEqual(Path(CODEC).read_text(), '//! Stub.\n')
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
        self.assertEqual(old, {path for path in FILES if path.endswith('.toml')} | {'crates/low/src/lib.rs'})
        self.assertTrue(kept[0].exists())

    def test_a_link_in_a_crate_below_does_not_make_the_codec_old(self):
        os.symlink('../../cadmpeg-codec-f3d/src/lib.rs', 'crates/low/src/linked.rs')
        subprocess.run(['git', 'add', 'crates/low/src/linked.rs'], check=True)
        reuse.restore()
        self.assertEqual(os.lstat('crates/low/src/linked.rs').st_mtime, reuse.OLD)
        self.assertNotEqual(os.stat(CODEC).st_mtime, reuse.OLD)


class WorkflowTests(unittest.TestCase):
    """A difference between the two workflows gives every pull request a key or a cache that no save has."""

    def test_the_save_and_the_test_jobs_agree(self):
        save, ci = ((ROOT / '.github/workflows' / name).read_text() for name in ('crate-saves.yml', 'ci.yml'))
        for pattern in (r'^  CARGO_\w+: .*', r'^          path: \|\n(?: {12}target/debug/.*\n)+'):
            self.assertEqual(set(re.findall(pattern, save, re.M)), set(re.findall(pattern, ci, re.M)))
        for codec in reuse.CODECS:
            scope = ci_scope.select(ROOT, [f'crates/cadmpeg-codec-{codec}/src/lib.rs'])
            self.assertEqual((scope['codec_scope'], scope['packages']), ([codec], reuse.selection(codec)))

    def test_every_shared_input_exists(self):
        for path in reuse.SHARED:
            self.assertTrue(list(ROOT.glob(path)), path)

    def test_codec_coverage_matches_registry(self):
        features = tomllib.loads((ROOT / 'crates/cadmpeg-registry/Cargo.toml').read_text())['features']
        registry_codecs = {
            dep.removeprefix('dep:cadmpeg-codec-')
            for deps in features.values()
            for dep in deps
            if dep.startswith('dep:cadmpeg-codec-')
        }
        self.assertEqual(set(reuse.CODECS), registry_codecs - {'step', 'usd'})
        self.assertEqual(len(reuse.CODECS), 21)
        self.assertEqual(reuse.BUILD_CODECS, ('f3d', 'sldprt'))
        self.assertIn('cadmpeg-codec-usd', reuse.UNDER_TEST)
        self.assertIn('cadmpeg-codec-solidcraft', reuse.UNDER_TEST)
        self.assertIn('scripts/ci_codec_families.py', reuse.SHARED)

    def test_two_crate_codec_family_preserves_sldprt_key_and_leaks_no_stubs(self):
        with tempfile.TemporaryDirectory() as folder, contextlib.chdir(folder):
            subprocess.run(['git', 'init', '-q'], check=True)
            helper = 'crates/cadmpeg-f3d-native/src/lib.rs'
            facade = 'crates/cadmpeg-codec-f3d/src/lib.rs'
            files = {
                'Cargo.toml': '[workspace]\nresolver = "2"\nmembers = ["crates/*"]\n',
                'scripts/ci_codec_families.py': '# family map\n',
                'crates/low/Cargo.toml': MANIFEST.format('low'),
                'crates/low/src/lib.rs': '//! Low.\n',
                'crates/cadmpeg-f3d-native/Cargo.toml': (
                    MANIFEST.format('cadmpeg-f3d-native') + 'low = { path = "../low" }\n'
                ),
                helper: '//! Native.\n',
                'crates/cadmpeg-codec-f3d/Cargo.toml': (
                    MANIFEST.format('cadmpeg-codec-f3d')
                    + 'low = { path = "../low" }\n'
                    + 'cadmpeg-f3d-native = { path = "../cadmpeg-f3d-native" }\n'
                ),
                facade: '//! Facade.\n',
                'crates/cadmpeg-codec-sldprt/Cargo.toml': (
                    MANIFEST.format('cadmpeg-codec-sldprt') + 'low = { path = "../low" }\n'
                ),
                'crates/cadmpeg-codec-sldprt/src/lib.rs': '//! SLDPRT.\n',
                'crates/cadmpeg-registry/Cargo.toml': (
                    MANIFEST.format('cadmpeg-registry')
                    + 'cadmpeg-codec-f3d = { path = "../cadmpeg-codec-f3d" }\n'
                    + 'cadmpeg-codec-sldprt = { path = "../cadmpeg-codec-sldprt" }\n'
                ),
                'crates/cadmpeg-registry/src/lib.rs': '//! Registry.\n',
                'crates/cadmpeg/Cargo.toml': (
                    MANIFEST.format('cadmpeg')
                    + 'cadmpeg-registry = { path = "../cadmpeg-registry" }\n'
                ),
                'crates/cadmpeg/src/lib.rs': '//! CLI.\n',
            }
            for path, text in files.items():
                Path(path).parent.mkdir(parents=True, exist_ok=True)
                Path(path).write_text(text)
                subprocess.run(['git', 'add', path], check=True)
            with patch.dict(
                ci_codec_families.CODEC_FAMILIES,
                {'f3d': ('cadmpeg-codec-f3d', 'cadmpeg-f3d-native')},
                clear=True,
            ):
                self.assertIn('cadmpeg-f3d-native', reuse.under_test())
                expected = ['cadmpeg', 'cadmpeg-codec-f3d', 'cadmpeg-f3d-native', 'cadmpeg-registry']
                self.assertEqual(reuse.selection('f3d'), expected)
                for edited in (facade, helper):
                    scope = ci_scope.select(Path(folder), [edited])
                    self.assertEqual((scope['codec_scope'], scope['packages']), (['f3d'], reuse.selection('f3d')))

                with contextlib.redirect_stdout(io.StringIO()) as out:
                    with patch.dict(os.environ, {'CI_CODEC_FEATURES': '["sldprt"]'}):
                        reuse.key()
                sldprt_before = out.getvalue()

                with contextlib.redirect_stdout(io.StringIO()) as out:
                    with patch.dict(os.environ, {'CI_CODEC_FEATURES': '["f3d"]'}):
                        reuse.key()
                f3d_before = out.getvalue()

                Path(helper).write_text('//! Native changed.\n')
                subprocess.run(['git', 'add', helper], check=True)

                with contextlib.redirect_stdout(io.StringIO()) as out:
                    with patch.dict(os.environ, {'CI_CODEC_FEATURES': '["sldprt"]'}):
                        reuse.key()
                self.assertEqual(out.getvalue(), sldprt_before)

                with contextlib.redirect_stdout(io.StringIO()) as out:
                    with patch.dict(os.environ, {'CI_CODEC_FEATURES': '["f3d"]'}):
                        reuse.key()
                self.assertEqual(out.getvalue(), f3d_before)

                kept = [
                    reuse.DEBUG / '.fingerprint/low-0123456789abcdef/lib-x',
                    reuse.DEBUG / 'deps/liblow-0123456789abcdef.rlib',
                ]
                dropped = [
                    reuse.DEBUG / '.fingerprint/cadmpeg-f3d-native-1123456789abcdef/lib-x',
                    reuse.DEBUG / 'deps/libcadmpeg-f3d-native-1123456789abcdef.rlib',
                ]
                for path in kept + dropped:
                    path.parent.mkdir(parents=True, exist_ok=True)
                    path.touch()
                reuse.prune()
                self.assertEqual([path.exists() for path in kept], [True, True])
                self.assertEqual([path.exists() for path in dropped], [False, False])

                reuse.isolate()
                self.assertTrue(Path('scripts/ci_codec_families.py').exists())
                self.assertEqual(Path('crates/low/src/lib.rs').read_text(), '//! Low.\n')
                self.assertEqual(Path(helper).read_text(), '//! Stub.\n')
                self.assertEqual(Path(facade).read_text(), '//! Stub.\n')

                reuse.restore()
                self.assertEqual(os.stat('crates/low/src/lib.rs').st_mtime, reuse.OLD)
                self.assertNotEqual(os.stat(helper).st_mtime, reuse.OLD)


if __name__ == '__main__':
    unittest.main()
