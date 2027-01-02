#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Check that CI selection retains dependents and conservatively handles inputs."""

import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import unittest
import tempfile
import tomllib
from unittest.mock import patch

from scripts import ci_codec_families
from scripts.ci_scope import STATIC_ONLY, parse_name_status, select, lock_dependents
from scripts.ci_cargo import command, main as cargo_main

ROOT = Path(__file__).resolve().parent.parent
INCLUDE = re.compile(r'include_(?:str|bytes)!\s*\(')
LITERAL = re.compile(r'"([^"]*)"')
MANIFEST_RELATIVE = re.compile(r'concat!\( ?env!\("CARGO_MANIFEST_DIR"\), ?"([^"]*)" ?,? ?\)')


def member_directories() -> dict[Path, str]:
    manifest = tomllib.loads((ROOT / 'Cargo.toml').read_text())
    return {directory: tomllib.loads((directory / 'Cargo.toml').read_text())['package']['name']
            for pattern in manifest['workspace']['members'] for directory in ROOT.glob(pattern)}


def cross_crate_reads(test: unittest.TestCase) -> tuple[set, set]:
    """Return (embedded, runtime) sets of (reader, source, target) for tracked targets."""
    tracked = subprocess.run(['git', 'ls-files', '-z'], cwd=ROOT, check=True,
                             capture_output=True).stdout.decode().split('\0')
    tracked_set = set(tracked)
    members = member_directories()
    embedded, runtime = set(), set()

    def record(found, name, directory, source, target):
        target = Path(os.path.normpath(target))
        if not target.is_relative_to(ROOT) or directory.is_relative_to(target):
            return
        relative = target.relative_to(ROOT).as_posix()
        if relative.startswith(directory.relative_to(ROOT).as_posix() + '/'):
            return
        files = [relative] if relative in tracked_set else sorted(
            path for path in tracked
            if path.startswith(relative + '/')
            and path not in STATIC_ONLY
            and not (path.startswith('corpus/') and Path(path).name == 'README.md')
        )[:1]
        if files:
            found.add((name, source.relative_to(ROOT).as_posix(), files[0]))

    rg = shutil.which('rg')
    rg_hits: set[Path] | None = None
    if rg is not None:
        dirs = [str(directory) for directory in members if directory.is_dir()]
        result = subprocess.run(
            [rg, '--no-config', '-l', '-0', '-g', '*.rs', '-e', r'include_(?:str|bytes)!|\.\./', *dirs],
            capture_output=True, text=True, errors='replace',
        )
        if result.returncode in (0, 1):
            rg_hits = {Path(entry).resolve() for entry in result.stdout.split('\0') if entry}

    for directory, name in members.items():
        if rg_hits is not None:
            resolved_dir = directory.resolve()
            sources = sorted(path for path in rg_hits if resolved_dir in path.parents)
        else:
            sources = list(directory.rglob('*.rs'))
        for source in sources:
            text = source.read_text()
            has_include = 'include_' in text
            has_sibling = '../' in text
            if not has_include and not has_sibling:
                continue
            spans = []
            if has_include:
                for match in INCLUDE.finditer(text):
                    end, depth = match.end(), 1
                    while depth:
                        depth += {'(': 1, ')': -1}.get(text[end], 0)
                        end += 1
                    spans.append((match.start(), end))
                    body = re.sub(r'\s+', ' ', text[match.end():end - 1]).strip()
                    if literal := re.fullmatch(r'"([^"]*)"', body):
                        target = source.parent / literal.group(1)
                    elif literal := MANIFEST_RELATIVE.fullmatch(body):
                        target = f'{directory}{literal.group(1)}'
                    else:
                        test.fail(f'{source}: unrecognized include form {body}')
                    record(embedded, name, directory, source, target)
            if has_sibling:
                rest = text
                for start, end in reversed(spans):
                    rest = rest[:start] + rest[end:]
                for literal in LITERAL.finditer(rest):
                    if literal.group(1).startswith('../'):
                        record(runtime, name, directory, source, directory / literal.group(1))
    return embedded, runtime


def ci_job(name: str) -> tuple[str, str]:
    """Return a CI job's body and its condition."""
    workflow = (ROOT / '.github/workflows/ci.yml').read_text()
    body = re.search(rf'^  {re.escape(name)}:\n(?P<body>.*?)(?=^  [a-z][a-z0-9-]*:\n|\Z)',
                     workflow, re.MULTILINE | re.DOTALL).group('body')
    return body, re.search(r'^    if: (.*)$', body, re.MULTILINE).group(1)


class ScopeTests(unittest.TestCase):
    def test_rust_gates_cancel_with_the_workflow_and_fail_closed(self):
        for job in ('static', 'lint', 'test-shards', 'features', 'fuzz', 'msrv', 'wasm32', 'cross-platform',
                    'audit'):
            with self.subTest(job=job):
                body, condition = ci_job(job)
                self.assertIn('!cancelled()', condition)
                self.assertNotIn('always()', condition)
                self.assertIn("needs.changes.result != 'success'", condition)
                self.assertIn('test "${{ needs.changes.result }}" = success', body)

    def test_required_test_check_runs_whenever_a_shard_should_have_run(self):
        _, shards = ci_job('test-shards')
        body, required = ci_job('test')
        self.assertIn('    name: test (stable)\n', body)
        # `!cancelled()` would skip the check, and a skipped required check passes.
        self.assertTrue(required.startswith('${{ always() && '), required)
        selected = shards.partition("needs.changes.result != 'cancelled' && ")[2]
        self.assertEqual(required.removeprefix('${{ always() && '), selected)
        self.assertIn('test "${{ needs.changes.result }} ${{ needs.test-shards.result }}" = "success success"',
                      body)

    def test_one_codec_splits_the_stable_tests(self):
        scope = select(ROOT, ['crates/cadmpeg-codec-f3d/src/lib.rs'])
        self.assertEqual(scope['codec_scope'], ['f3d'])
        self.assertEqual(scope['test_shards'], ['codec', 'CLI'])
        for codec in ('sldprt', 'creo', 'solidcraft'):
            with self.subTest(codec=codec):
                scope = select(ROOT, [f'crates/cadmpeg-codec-{codec}/src/lib.rs'])
                self.assertEqual(scope['codec_scope'], [codec])
                self.assertEqual(scope['test_shards'], ['workspace'])
        for paths in (['crates/cadmpeg-codec-step/src/lib.rs'],
                      ['crates/cadmpeg-codec-f3d/src/lib.rs', 'crates/cadmpeg-codec-creo/src/lib.rs'],
                      ['crates/cadmpeg-codec-f3d/src/lib.rs', 'crates/cadmpeg/src/main.rs'],
                      ['crates/cadmpeg-ir/src/lib.rs'],
                      ['.github/workflows/ci.yml']):
            with self.subTest(paths=paths):
                self.assertEqual(select(ROOT, paths)['test_shards'], ['workspace'])

    def test_layout_tables_fold_into_test_shards_for_rust_prs(self):
        shards_body, _ = ci_job('test-shards')
        features_body, features_if = ci_job('features')
        self.assertIn(
            "(needs.changes.outputs.layout == 'true' && needs.changes.outputs.rust != 'true')",
            features_if,
        )
        self.assertIn(
            "      - name: Layout tables\n"
            "        if: needs.changes.outputs.layout == 'true' && needs.changes.outputs.rust != 'true'\n"
            "        run: cargo test -q -p cadmpeg-layout-tables",
            features_body,
        )
        self.assertIn(
            "      - name: Layout tables\n"
            "        if: needs.changes.outputs.layout == 'true' && matrix.shard != 'codec'\n"
            "        run: cargo test -q -p cadmpeg-layout-tables",
            shards_body,
        )
        for paths, expected_shards in (
            (['crates/cadmpeg-codec-f3d/src/lib.rs'], ['codec', 'CLI']),
            (['crates/cadmpeg-codec-sldprt/src/lib.rs'], ['workspace']),
            (['crates/cadmpeg-codec-f3d/src/lib.rs', 'crates/cadmpeg-codec-creo/src/lib.rs'], ['workspace']),
        ):
            with self.subTest(paths=paths):
                scope = select(ROOT, paths)
                self.assertTrue(scope['rust'])
                self.assertFalse(scope['full'])
                self.assertTrue(scope['layout'])
                self.assertEqual(scope['test_shards'], expected_shards)
                self.assertTrue(any(shard != 'codec' for shard in scope['test_shards']))
        toml_only = select(ROOT, ['docs/layouts/iges.toml'])
        self.assertFalse(toml_only['rust'])
        self.assertFalse(toml_only['full'])
        self.assertTrue(toml_only['layout'])

    def test_crate_save_key_step_guards_single_codec_scope(self):
        shards_body, _ = ci_job('test-shards')
        expected = (
            "        if: github.event_name == 'pull_request' && needs.changes.outputs.full != 'true'"
            " && startsWith(needs.changes.outputs.codec_scope, '[\"')"
            " && !contains(needs.changes.outputs.codec_scope, ',')\n"
        )
        self.assertIn(expected, shards_body)
        for codecs, wanted in (
            ([], False),
            (['f3d'], True),
            (['sldprt'], True),
            (['f3d', 'sldprt'], False),
            (['creo', 'f3d'], False),
        ):
            raw = json.dumps(codecs, separators=(',', ':'))
            with self.subTest(codec_scope=raw):
                self.assertEqual(raw.startswith('["') and ',' not in raw, wanted)

    def test_freecad_interop_skips_draft_prs(self):
        workflow = (ROOT / '.github/workflows/freecad-interop.yml').read_text()
        self.assertIn('    types: [opened, synchronize, reopened, ready_for_review]\n', workflow)
        self.assertIn('    if: github.event.pull_request.draft != true\n', workflow)

    def test_cargo_command_preserves_arguments(self):
        self.assertEqual(command(['test', '--doc'], ['cadmpeg-core', 'cadmpeg-ir']),
                         ['cargo', 'test', '-q', '-p', 'cadmpeg-core',
                          '-p', 'cadmpeg-ir', '--doc'])
        with self.assertRaises(ValueError):
            command(['test'], [])

    def test_cli_only_has_no_library_doc_tests(self):
        with patch.dict('os.environ', {'CI_PACKAGES': '["cadmpeg"]', 'CI_FULL': 'false'}), \
                patch('sys.argv', ['ci_cargo.py', 'test', '--doc']), \
                patch('scripts.ci_cargo.subprocess.run') as run:
            self.assertEqual(cargo_main(), 0)
            run.assert_not_called()

    def test_layout_crate_has_no_library_doc_tests(self):
        with patch.dict('os.environ', {'CI_PACKAGES': '["cadmpeg-layout-tables"]', 'CI_FULL': 'false'}), \
                patch('sys.argv', ['ci_cargo.py', 'test', '--doc']), \
                patch('scripts.ci_cargo.subprocess.run') as run:
            self.assertEqual(cargo_main(), 0)
            run.assert_not_called()

    def test_documentation_gate_keeps_selected_features(self):
        with patch.dict('os.environ', {'CI_PACKAGES': '["cadmpeg","cadmpeg-ir"]', 'CI_FULL': 'false'}), \
                patch('sys.argv', ['ci_cargo.py', 'test', '--doc']), \
                patch('scripts.ci_cargo.subprocess.run') as run:
            run.return_value.returncode = 0
            self.assertEqual(cargo_main(), 0)
            run.assert_called_once_with(['cargo', 'test', '-q', '-p', 'cadmpeg',
                                         '-p', 'cadmpeg-ir', '--doc'])

    def test_full_gate_uses_cargo_workspace_membership(self):
        self.assertEqual(command(['test', '--bins', '--tests'], [], full=True),
                         ['cargo', 'test', '-q', '--workspace', '--bins', '--tests'])

    def test_codec_features_use_registry_feature_names(self):
        result = command(['check'], ['cadmpeg', 'cadmpeg-registry'], codecs=['freecad', 'inventor'])
        self.assertIn('--no-default-features', result)
        self.assertIn('cadmpeg/fcstd,cadmpeg-registry/fcstd,cadmpeg/inventor,cadmpeg-registry/inventor', result)

    def test_wasm32_gate_excludes_host_only_crates_on_full_and_scoped_runs(self):
        full = command(['check', '--target', 'wasm32-unknown-unknown', '--lib'], [], full=True)
        self.assertEqual(full, [
            'cargo', 'check', '-q', '--workspace',
            '--exclude', 'cadmpeg',
            '--exclude', 'cadmpeg-layout-tables',
            '--exclude', 'cadmpeg-test-support',
            '--target', 'wasm32-unknown-unknown', '--lib',
        ])
        scoped = command(
            ['check', '--target', 'wasm32-unknown-unknown', '--lib'],
            ['cadmpeg', 'cadmpeg-codec-step', 'cadmpeg-registry'],
            codecs=['step'],
        )
        self.assertEqual(scoped, [
            'cargo', 'check', '-q',
            '-p', 'cadmpeg-codec-step', '-p', 'cadmpeg-registry',
            '--no-default-features', '--features', 'cadmpeg-registry/step',
            '--target', 'wasm32-unknown-unknown', '--lib',
        ])

    def test_wasm32_gate_skips_when_only_host_only_crates_selected(self):
        with patch.dict('os.environ', {'CI_PACKAGES': '["cadmpeg", "cadmpeg-layout-tables"]', 'CI_FULL': 'false'}), \
                patch('sys.argv', ['ci_cargo.py', 'check', '--target', 'wasm32-unknown-unknown', '--lib']), \
                patch('scripts.ci_cargo.subprocess.run') as run:
            self.assertEqual(cargo_main(), 0)
            run.assert_not_called()

    def test_documentation_source_scan_requires_only_prose(self):
        self.assertTrue(select(ROOT, ['docs/formats/f3d.md'])['prose_only'])
        self.assertFalse(select(ROOT, ['docs/formats/f3d.md', 'crates/cadmpeg-core/src/lib.rs'])['prose_only'])
        self.assertFalse(select(ROOT, ['docs/decode-resource-caps.md'])['prose_only'])

    def test_codec_only_fuzz_scope_widens_for_shared_inputs(self):
        self.assertEqual(select(ROOT, ['crates/cadmpeg-codec-inventor/src/lib.rs'])['codec_scope'], ['inventor'])
        self.assertEqual(select(ROOT, ['crates/cadmpeg-core/src/lib.rs'])['codec_scope'], [])
        self.assertEqual(select(ROOT, ['crates/cadmpeg-codec-step/src/lib.rs'])['codec_scope'],
                         ['alibre', 'f3d', 'freecad', 'ironcad', 'onshape', 'solidcraft', 'step'])

    def test_codec_scope_widens_for_noncodec_fuzz_dependents(self):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            (root / 'Cargo.toml').write_text('[workspace]\nmembers=["crates/codec", "crates/shared"]\n')
            for directory, manifest in {
                'codec': '[package]\nname="cadmpeg-codec-example"\n',
                'shared': '[package]\nname="shared"\n[dependencies]\ncadmpeg-codec-example={path="../codec"}\n',
                'cadmpeg-fuzz': '[dependencies]\nrenamed={package="shared",path="../shared"}\n',
            }.items():
                package = root / 'crates' / directory
                package.mkdir(parents=True)
                (package / 'Cargo.toml').write_text(manifest)
            scope = select(root, ['crates/codec/src/lib.rs'])
            self.assertTrue(scope['fuzz'])
            self.assertEqual(scope['codec_scope'], [])

    def test_package_manifest_changes_keep_feature_unification_coverage(self):
        self.assertTrue(select(ROOT, ['crates/cadmpeg-codec-rhino/Cargo.toml'])['full'])
        scope = select(ROOT, ['crates/cadmpeg-fuzz/Cargo.toml'])
        self.assertFalse(scope['rust'])
        self.assertTrue(scope['fuzz'])

    def test_graph_keeps_renamed_workspace_target_build_and_dev_dependencies(self):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            (root / 'Cargo.toml').write_text(
                '[workspace]\nmembers=["crates/*"]\nexclude=["crates/excluded"]\n'
                '[workspace.dependencies]\nalias={package="shared",path="crates/shared"}\n')
            manifests = {
                'shared': '',
                'dev-child': '[dev-dependencies]\nalias={workspace=true}\n',
                'target-child': '[target.\'cfg(windows)\'.dependencies]\nrenamed={package="shared",path="../shared"}\n',
                'build-child': '[build-dependencies]\nshared={path="../shared"}\n',
                'application': '[dependencies]\n"dev-child"={path="../dev-child"}\n"target-child"={path="../target-child"}\n"build-child"={path="../build-child"}\n',
                'excluded': '',
            }
            for name, dependencies in manifests.items():
                directory = root / 'crates' / name
                directory.mkdir(parents=True)
                (directory / 'Cargo.toml').write_text(f'[package]\nname="{name}"\n' + dependencies)
            expected = sorted(set(manifests) - {'excluded'})
            self.assertEqual(select(root, ['crates/shared/src/lib.rs'])['packages'], expected)
            self.assertEqual(select(root, [], full=True)['packages'], expected)

    def test_bounded_gate_tool_change_selects_iges(self):
        scope = select(ROOT, ['scripts/verify-iges-bounded.py'])
        self.assertIn('cadmpeg-codec-iges', scope['packages'])
        self.assertTrue(scope['iges'])

    def test_inventor_tool_keeps_cli_evidence_coverage(self):
        for path in ('scripts/inventor-evidence.py', 'scripts/test_inventor_evidence.py'):
            scope = select(ROOT, [path])
            self.assertIn('cadmpeg-codec-inventor', scope['packages'])
            self.assertIn('cadmpeg', scope['packages'])
            self.assertTrue(scope['rust'])
            self.assertFalse(scope['iges'])
            self.assertTrue(scope['inventor_cli'])

    def test_inventor_cli_evidence_follows_its_dependencies(self):
        self.assertTrue(select(ROOT, ['crates/cadmpeg-codec-inventor/src/lib.rs'])['inventor_cli'])
        self.assertTrue(select(ROOT, ['crates/cadmpeg-core/src/lib.rs'])['inventor_cli'])
        self.assertTrue(select(ROOT, ['crates/cadmpeg/src/main.rs'])['inventor_cli'])
        self.assertFalse(select(ROOT, ['crates/cadmpeg-codec-rhino/src/lib.rs'])['inventor_cli'])
        self.assertTrue(select(ROOT, ['corpus/manifest.toml'])['inventor_cli'])
        head_manifest = (ROOT / 'corpus/manifest.toml').read_text()
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            (root / 'Cargo.toml').write_text((ROOT / 'Cargo.toml').read_text())
            (root / 'crates').symlink_to(ROOT / 'crates')
            (root / 'docs').symlink_to(ROOT / 'docs')
            (root / 'corpus').mkdir()
            added_row = (
                '\n[[file]]\nfilename = "f3d/added.f3d"\nformat = "f3d"\n'
                'dialect = "f3d:zip"\nauthor = "a"\nauthoring_app = "Fusion"\n'
                'authoring_app_version = "1"\nlicense = "CC0-1.0"\n'
                'sha256 = "00"\nnotes = "n"\n'
            )
            (root / 'corpus/manifest.toml').write_text(head_manifest + added_row)
            self.assertFalse(select(root, ['corpus/manifest.toml'],
                                    base_manifest=head_manifest)['inventor_cli'])

    def test_python_only_skips_rust(self):
        for path in ('scripts/check-deny-census.py', 'scripts/check-rust-policy.py',
                     'scripts/test_check_rust_policy.py', 'scripts/cut_release.py',
                     'scripts/test_cut_release.py', 'scripts/name-validation-rules.py',
                     'scripts/test_name_validation_rules.py', 'scripts/release-notes.py',
                     'scripts/test_release_notes.py'):
            with self.subTest(path=path):
                scope = select(ROOT, [path])
                self.assertFalse(scope['full'])
                self.assertFalse(scope['rust'])
                self.assertFalse(scope['fuzz'])
                self.assertTrue(scope['static'])

    def test_changelog_fragments_skip_rust_and_fail_closed(self):
        scope = select(ROOT, ['changelog.d/foo.md'])
        self.assertFalse(scope['full'])
        self.assertFalse(scope['rust'])
        self.assertFalse(scope['fuzz'])
        self.assertFalse(scope['layout'])
        self.assertTrue(scope['static'])
        for path in ('changelog.d/nested/foo.md', 'changelog.d/foo.rs'):
            with self.subTest(path=path):
                self.assertTrue(select(ROOT, [path])['full'])

    def test_preflight_tools_skip_rust(self):
        scope = select(ROOT, ['scripts/preflight.py', 'scripts/preflight_branch.py',
                              'scripts/test_preflight_branch.py'])
        self.assertFalse(scope['rust'])
        self.assertFalse(scope['full'])

    def test_only_named_preflight_tools_skip_rust(self):
        for path in ['scripts/preflight-data.json', 'scripts/preflight/helper.py',
                     'scripts/sub/preflight_x.py', 'scripts/preflightx.py']:
            with self.subTest(path=path):
                self.assertTrue(select(ROOT, [path])['full'])

    def test_codec_selects_facade_and_cli_dependents(self):
        scope = select(ROOT, ['crates/cadmpeg-codec-iges/src/reader.rs'])
        self.assertIn('cadmpeg-codec-iges', scope['packages'])
        self.assertIn('cadmpeg-registry', scope['packages'])
        self.assertIn('cadmpeg', scope['packages'])
        self.assertNotIn('cadmpeg-codec-step', scope['packages'])
        self.assertTrue(scope['iges'])
        self.assertTrue(scope['fuzz'])

    def test_other_codec_does_not_repeat_bounded_iges_gate(self):
        scope = select(ROOT, ['crates/cadmpeg-codec-rhino/src/reader.rs'])
        self.assertIn('cadmpeg', scope['packages'])
        self.assertFalse(scope['iges'])
        for owner in ('cadmpeg', 'cadmpeg-registry'):
            self.assertTrue(select(ROOT, [f'crates/{owner}/src/main.rs'])['iges'])

    def test_golden_document_selects_the_sweep_that_walks_it(self):
        source = select(ROOT, ['crates/cadmpeg-codec-nx/src/lib.rs'])['packages']
        golden = select(ROOT, ['crates/cadmpeg-codec-nx/tests/golden/decode/part.json'])['packages']
        self.assertNotIn('cadmpeg-test-support', source)
        self.assertEqual(golden, sorted([*source, 'cadmpeg-test-support']))

    def test_core_selects_every_codec(self):
        scope = select(ROOT, ['crates/cadmpeg-core/src/decode/context.rs'])
        full = select(ROOT, [], full=True)
        # cadmpeg-derive is a dependency of cadmpeg-core, not a dependent.
        self.assertEqual(
            scope['packages'],
            [package for package in full['packages'] if package != 'cadmpeg-derive'],
        )
        self.assertTrue(scope['schema'])

    def test_fuzz_only_keeps_independent_workspace_gate(self):
        scope = select(ROOT, ['crates/cadmpeg-fuzz/fuzz_targets/iges.rs'])
        self.assertFalse(scope['rust'])
        self.assertTrue(scope['fuzz'])
        self.assertFalse(scope['schema'])

    def test_move_includes_both_old_and_new_owners(self):
        scope = select(ROOT, ['crates/cadmpeg-codec-step/src/removed.rs',
                              'crates/cadmpeg-codec-iges/src/added.rs'])
        self.assertIn('cadmpeg-codec-step', scope['packages'])
        self.assertIn('cadmpeg-codec-iges', scope['packages'])

    def test_fixture_is_owned_by_codec(self):
        scope = select(ROOT, ['crates/cadmpeg-codec-step/tests/golden/fixtures/input.step'])
        self.assertIn('cadmpeg-codec-step', scope['packages'])
        self.assertIn('cadmpeg', scope['packages'])

    def test_shared_and_unknown_inputs_use_full_gate(self):
        for path in ['Cargo.toml', 'Cargo.lock', 'rust-toolchain.toml',
                     '.cargo/config.toml', '.github/workflows/ci.yml',
                     '.github/actions/pinned-rust/action.yml',
                     'docs/formats-index.toml', 'corpus/iges-envelope-a.toml',
                     'scripts/generator.sh', 'scripts/check-unclassified.py',
                     'scripts/set-workspace-version.py',
                     'scripts/ci_scope.py', 'scripts/test_ci_scope.py', 'unknown.txt']:
            with self.subTest(path=path):
                self.assertTrue(select(ROOT, [path])['full'])

    def test_main_uses_full_gate_even_for_python(self):
        scope = select(ROOT, ['scripts/check-deny-census.py'], full=True)
        self.assertTrue(scope['full'])
        self.assertTrue(scope['rust'])
        self.assertTrue(scope['schema'])

    def test_layout_tables_and_specifications_select_the_layout_table_test(self):
        for path in ('docs/layouts/iges.toml', 'docs/formats/step.md'):
            with self.subTest(path=path):
                scope = select(ROOT, [path])
                self.assertFalse(scope['full'])
                self.assertEqual(scope['packages'], [])
                self.assertTrue(scope['layout'])

    def test_layout_crate_and_generated_code_select_layout_gate(self):
        for path in ('crates/cadmpeg-codec-f3d/src/layout.rs',
                     'crates/cadmpeg-codec-f3d/src/layout/part.rs'):
            with self.subTest(path=path):
                self.assertTrue(select(ROOT, [path])['layout'])
        scope = select(ROOT, ['crates/cadmpeg-layout-tables/tests/layout_tables/main.rs'])
        self.assertIn('cadmpeg-layout-tables', scope['packages'])
        self.assertFalse(scope['layout'])
        scope = select(ROOT, ['crates/cadmpeg-codec-f3d/src/decoder.rs'])
        self.assertNotIn('cadmpeg-layout-tables', scope['packages'])
        self.assertTrue(scope['layout'])
        self.assertFalse(select(ROOT, ['crates/cadmpeg-codec-step/src/lib.rs'])['layout'])
        self.assertTrue(select(ROOT, ['crates/cadmpeg-registry/docs/dialects.toml'])['layout'])
        self.assertFalse(select(ROOT, [], full=True)['layout'])
        self.assertIn('cadmpeg-layout-tables', select(ROOT, [], full=True)['packages'])

    def test_annex_inputs_select_static_checks_without_schema_build(self):
        for path in ('docs/cadir-v11.md', 'scripts/generate-annex-a.py',
                     'scripts/test_generate_annex_a.py'):
            with self.subTest(path=path):
                scope = select(ROOT, [path])
                self.assertTrue(scope['static'])
                self.assertFalse(scope['full'])
                self.assertFalse(scope['rust'])
                self.assertFalse(scope['schema'])

    def test_embedded_document_selects_its_reader(self):
        scope = select(ROOT, ['docs/dialect-id-conformance.toml'])
        self.assertFalse(scope['full'])
        self.assertIn('cadmpeg-core', scope['packages'])

    def test_every_cross_crate_read_selects_its_reader(self):
        embedded, runtime = cross_crate_reads(self)
        self.assertGreater(len(embedded), 0)
        self.assertGreater(len(runtime), 0)
        misses = []
        for reader, source, target in sorted(embedded | runtime):
            scope = select(ROOT, [target])
            if not scope['full'] and reader not in scope['packages']:
                misses.append(f'{target} is read by {reader} ({source})')
        self.assertEqual(misses, [])

    def test_dialect_registry_selects_the_crates_whose_tests_embed_it(self):
        scope = select(ROOT, ['crates/cadmpeg-registry/docs/dialects.toml'])
        for package in ('cadmpeg-test-support', 'cadmpeg-asm', 'cadmpeg-codec-catia',
                        'cadmpeg-parasolid'):
            with self.subTest(package=package):
                self.assertIn(package, scope['packages'])

    def test_measurement_contract_selects_measure_crate(self):
        scope = select(ROOT, ['docs/measurement.md'])
        self.assertFalse(scope['full'])
        self.assertIn('cadmpeg-measure', scope['packages'])
        self.assertTrue(scope['rust'])

    def test_prose_and_static_tables_skip_rust(self):
        for path in ('docs/architecture.md', 'README.md', 'docs/allocation-boundaries.toml',
                     'docs/arithmetic-boundaries.toml', 'docs/codec-facade.toml',
                     'docs/indexing-boundaries.toml', '.github/dependabot.yml',
                     'crates/cadmpeg-codec-inventor/README.md'):
            with self.subTest(path=path):
                scope = select(ROOT, [path])
                self.assertFalse(scope['rust'])
                self.assertFalse(scope['fuzz'])
                self.assertTrue(scope['static'])

    def test_workflows_outside_the_gate_skip_rust(self):
        for name in ('release.yml', 'cut-release.yml', 'audit.yml', 'codeql.yml', 'dco.yml',
                     'new-workflow.yml'):
            with self.subTest(name=name):
                self.assertFalse(select(ROOT, [f'.github/workflows/{name}'])['rust'])

    def test_workflow_called_by_ci_uses_full_gate(self):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            (root / 'Cargo.toml').write_text('[workspace]\nmembers=[]\n')
            workflow = root / '.github/workflows/ci.yml'
            workflow.parent.mkdir(parents=True)
            workflow.write_text('jobs:\n  build:\n    uses: ./.github/workflows/build.yml\n')
            self.assertTrue(select(root, ['.github/workflows/build.yml'])['full'])

    def test_lock_dependents_follow_the_resolved_graph(self):
        old = (
            'version = 4\n'
            '[[package]]\nname = "app"\nversion = "1.0.0"\ndependencies = ["lib"]\n'
            '[[package]]\nname = "lib"\nversion = "1.0.0"\ndependencies = ["leaf"]\n'
            '[[package]]\nname = "other"\nversion = "1.0.0"\ndependencies = ["unrelated"]\n'
            '[[package]]\nname = "leaf"\nversion = "0.1.0"\n'
            'source = "registry+https://github.com/rust-lang/crates.io-index"\n'
            '[[package]]\nname = "unrelated"\nversion = "0.1.0"\n'
            'source = "registry+https://github.com/rust-lang/crates.io-index"\n')
        names = {'app', 'lib', 'other'}
        bumped = old.replace('name = "leaf"\nversion = "0.1.0"', 'name = "leaf"\nversion = "0.1.1"')
        self.assertEqual(lock_dependents(old, bumped, names), {'app', 'lib'})
        member_version = old.replace('name = "lib"\nversion = "1.0.0"', 'name = "lib"\nversion = "1.1.0"')
        self.assertEqual(lock_dependents(old, member_version, names), set())
        self.assertEqual(lock_dependents(old, old, names), set())

    def test_lock_without_a_base_uses_full_gate(self):
        self.assertTrue(select(ROOT, ['Cargo.lock'])['full'])

    def test_unchanged_lock_entries_select_no_package(self):
        lock = (ROOT / 'Cargo.lock').read_text()
        scope = select(ROOT, ['Cargo.lock'], base_lock=lock)
        self.assertFalse(scope['full'])
        self.assertEqual(scope['packages'], [])
        self.assertTrue(scope['audit'])

    def test_audit_follows_dependency_inputs(self):
        self.assertFalse(select(ROOT, ['crates/cadmpeg-codec-step/src/lib.rs'])['audit'])
        self.assertTrue(select(ROOT, ['crates/cadmpeg-codec-step/Cargo.toml'])['audit'])

    def test_cache_writer_widens_cache_key_changes_to_full_gate(self):
        lock = (ROOT / 'Cargo.lock').read_text()
        self.assertTrue(select(ROOT, ['Cargo.lock'], base_lock=lock, cache_writer=True)['full'])
        self.assertTrue(select(ROOT, ['rust-toolchain.toml'], cache_writer=True)['full'])
        scope = select(ROOT, ['crates/cadmpeg-codec-rhino/src/reader.rs'], cache_writer=True)
        self.assertFalse(scope['full'])
        self.assertIn('cadmpeg-codec-rhino', scope['packages'])

    def test_tested_commit_selects_no_gate(self):
        scope = select(ROOT, ['crates/cadmpeg-codec-rhino/src/reader.rs'], tested=True)
        self.assertFalse(scope['rust'])
        self.assertFalse(scope['fuzz'])
        self.assertFalse(scope['static'])
        self.assertFalse(scope['audit'])
        self.assertFalse(scope['inventor_cli'])
        self.assertFalse(scope['package_check'])
        self.assertFalse(scope['package_verify'])
        self.assertFalse(select(ROOT, ['Cargo.toml'], tested=True)['full'])

    def test_single_codec_gates_follow_their_build_inputs(self):
        other = select(ROOT, ['crates/cadmpeg-codec-f3d/src/lib.rs'])
        self.assertFalse(other['sldprt_cli'])
        self.assertFalse(other['step_cli'])
        step = select(ROOT, ['crates/cadmpeg-codec-step/src/lib.rs'])
        self.assertTrue(step['sldprt_cli'])
        self.assertTrue(step['step_cli'])
        for path in ('crates/cadmpeg-registry/src/lib.rs', 'crates/cadmpeg-core/src/lib.rs'):
            with self.subTest(path=path):
                scope = select(ROOT, [path])
                self.assertTrue(scope['sldprt_cli'])
                self.assertTrue(scope['step_cli'])

    def test_specification_edit_runs_only_the_layout_table_test(self):
        scope = select(ROOT, ['docs/formats/f3d.md'])
        self.assertEqual(scope['packages'], [])
        self.assertTrue(scope['layout'])
        for output in ('fuzz', 'sldprt_cli', 'step_cli', 'iges', 'schema'):
            with self.subTest(output=output):
                self.assertFalse(scope[output])

    def test_specification_with_rust_runs_layout_gate(self):
        scope = select(ROOT, ['docs/formats/f3d.md', 'crates/cadmpeg-codec-f3d/src/lib.rs'])
        self.assertTrue(scope['rust'])
        self.assertTrue(scope['layout'])
        self.assertIn('cadmpeg', scope['packages'])

    def test_corpus_manifest_selects_added_row_codec_and_fails_closed(self):
        self.assertTrue(select(ROOT, ['corpus/manifest.toml'])['full'])
        base_manifest = (
            '[[file]]\nfilename = "f3d/existing.f3d"\nformat = "f3d"\nsha256 = "aa"\n'
        )

        def run_manifest(old: str | None, new: str) -> dict:
            with tempfile.TemporaryDirectory() as folder:
                root = Path(folder)
                (root / 'Cargo.toml').write_text((ROOT / 'Cargo.toml').read_text())
                (root / 'crates').symlink_to(ROOT / 'crates')
                (root / 'docs').symlink_to(ROOT / 'docs')
                (root / 'corpus').mkdir()
                (root / 'corpus/manifest.toml').write_text(new)
                return select(root, ['corpus/manifest.toml'], base_manifest=old)

        f3d_added = base_manifest + (
            '\n[[file]]\nfilename = "f3d/new.f3d"\nformat = "f3d"\nsha256 = "bb"\n'
        )
        scope = run_manifest(base_manifest, f3d_added)
        self.assertFalse(scope['full'])
        self.assertEqual(scope['codec_scope'], ['f3d'])
        self.assertEqual(scope['test_shards'], ['codec', 'CLI'])
        self.assertEqual(
            scope['packages'],
            sorted(['cadmpeg', *ci_codec_families.family_crates('f3d'), 'cadmpeg-registry']),
        )
        self.assertTrue(scope['fuzz'])
        self.assertFalse(scope['schema'])
        self.assertFalse(scope['step_cli'])
        self.assertFalse(scope['sldprt_cli'])

        fcstd_added = base_manifest + (
            '\n[[file]]\nfilename = "freecad_fcstd/fixtures/new.FCStd"\nformat = "fcstd"\nsha256 = "cc"\n'
        )
        scope = run_manifest(base_manifest, fcstd_added)
        self.assertFalse(scope['full'])
        self.assertEqual(scope['codec_scope'], ['freecad'])
        self.assertEqual(scope['test_shards'], ['workspace'])
        self.assertEqual(scope['packages'], ['cadmpeg', 'cadmpeg-codec-freecad', 'cadmpeg-registry'])

        # `onshape` enables `step`, and `step` reaches 7 codecs via reverse dependencies.
        for fmt in ('onshape', 'step', 'usd'):
            with self.subTest(format=fmt):
                row = f'\n[[file]]\nfilename = "x/new.bin"\nformat = "{fmt}"\nsha256 = "dd"\n'
                self.assertTrue(run_manifest(base_manifest, base_manifest + row)['full'])

        # Missing base, duplicates, modified/deleted rows, unknown format, top-level edit, comment-only.
        for label, old, new in (
            ('missing_base', None, f3d_added),
            ('duplicate_new', base_manifest, base_manifest + '\n' + base_manifest),
            ('duplicate_old', base_manifest + '\n' + base_manifest, base_manifest + '\n' + base_manifest + '\n[[file]]\nfilename = "f3d/n.f3d"\nformat = "f3d"\nsha256 = "cc"\n'),
            ('modified_row', base_manifest, base_manifest.replace('"aa"', '"zz"') + '\n[[file]]\nfilename = "f3d/n.f3d"\nformat = "f3d"\nsha256 = "cc"\n'),
            ('deleted_row', base_manifest, '[[file]]\nfilename = "f3d/new.f3d"\nformat = "f3d"\nsha256 = "bb"\n'),
            ('unknown_format', base_manifest, base_manifest + '\n[[file]]\nfilename = "x/n.x"\nformat = "nosuch"\nsha256 = "cc"\n'),
            ('top_level_edit', base_manifest, 'version = 1\n' + f3d_added),
            ('no_added_rows', base_manifest, base_manifest + '# comment\n'),
        ):
            with self.subTest(case=label):
                self.assertTrue(run_manifest(old, new)['full'])

    def test_corpus_added_fixtures_and_readmes_route_safely(self):
        for path, expected_codec, expected_shards in (
            ('corpus/f3d/new_part.f3d', 'f3d', ['codec', 'CLI']),
            ('corpus/f3d/new_asm.f3z', 'f3d', ['codec', 'CLI']),
            ('corpus/freecad_fcstd/fixtures/new.FCStd', 'freecad', ['workspace']),
            ('corpus/freecad_fcstd/fixtures/recipes/1.1.4-F99a.FCStd', 'freecad', ['workspace']),
            ('corpus/alibre/new_part.AD_PRT', 'alibre', ['workspace']),
            ('corpus/alibre/new_asm.AD_ASM', 'alibre', ['workspace']),
            ('corpus/alibre/new_smp.AD_SMP', 'alibre', ['workspace']),
            ('corpus/sldprt/new_part.SLDPRT', 'sldprt', ['workspace']),
            ('corpus/ironcad/new_scene.ics', 'ironcad', ['workspace']),
        ):
            with self.subTest(added=path):
                scope = select(ROOT, [path], statuses={path: 'A'})
                self.assertFalse(scope['full'])
                self.assertEqual(scope['codec_scope'], [expected_codec])
                self.assertEqual(scope['test_shards'], expected_shards)
                self.assertEqual(
                    scope['packages'],
                    sorted(['cadmpeg', *ci_codec_families.family_crates(expected_codec), 'cadmpeg-registry']),
                )

        # Missing status or any non-`A` status fails closed.
        for status in (None, {}, {'corpus/f3d/new.f3d': 'M'},
                       {'corpus/f3d/new.f3d': 'D'}, {'corpus/f3d/new.f3d': 'R100'}):
            with self.subTest(statuses=status):
                self.assertTrue(select(ROOT, ['corpus/f3d/new.f3d'], statuses=status)['full'])

        # Non-native additions in multi-format control dirs, scripts, nist-pmi, and iges table fail closed.
        for path in (
            'corpus/alibre/new_twin.stp',
            'corpus/alibre/scrub_cc0.py',
            'corpus/sldprt/new_twin.STEP',
            'corpus/ironcad/new_twin.sat',
            'corpus/ironcad/new_twin.stp',
            'corpus/ironcad/new_twin.x_t',
            'corpus/freecad_fcstd/author_new_fixture.py',
            'corpus/iges-envelope-a.toml',
            'corpus/nist-pmi/step/new.stp',
            'corpus/unknown/new.bin',
        ):
            with self.subTest(fail_closed=path):
                self.assertTrue(select(ROOT, [path], statuses={path: 'A'})['full'])

        # Multiple codec additions fail closed (not a single-codec owner set).
        both = ['corpus/f3d/a.f3d', 'corpus/freecad_fcstd/fixtures/b.FCStd']
        self.assertTrue(select(ROOT, both, statuses={p: 'A' for p in both})['full'])

        # All `corpus/**/README.md` and `STATIC_ONLY` short-circuit before `read_by`.
        for path in (
            'corpus/README.md',
            'corpus/manifest.example.toml',
            'corpus/f3d/README.md',
            'corpus/freecad_fcstd/fixtures/recipes/README.md',
            'corpus/ironcad/README.md',
            'corpus/nist-pmi/README.md',
        ):
            with self.subTest(readme_or_static=path):
                scope = select(ROOT, [path], statuses={path: 'M'})
                self.assertFalse(scope['full'])
                self.assertFalse(scope['rust'])
                self.assertEqual(scope['packages'], [])
                self.assertTrue(scope['static'])

    def test_parse_name_status_handles_no_renames_and_renames(self):
        self.assertEqual(
            parse_name_status('A\0corpus/f3d/a.f3d\0M\0corpus/f3d/README.md\0R100\0old\0new\0'),
            {'corpus/f3d/a.f3d': 'A', 'corpus/f3d/README.md': 'M', 'old': 'R100', 'new': 'R100'},
        )

    def test_single_codec_feature_gate_checks_f3d_and_sldprt_tests(self):
        features_body, _ = ci_job('features')
        self.assertIn('if: needs.changes.outputs.sldprt_cli == \'true\'', features_body)
        self.assertIn('RUSTC_WRAPPER="$PWD/scripts/ci_rustc_lock.py"', features_body)
        self.assertIn('for codec in f3d sldprt; do', features_body)
        self.assertIn('--features "cadmpeg/${codec},cadmpeg-registry/${codec}" --tests', features_body)

    def test_specification_with_unrelated_package_keeps_layout_gate(self):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            (root / 'Cargo.toml').write_text('[workspace]\nmembers=["crates/*"]\n')
            package = root / 'crates' / 'independent'
            package.mkdir(parents=True)
            (package / 'Cargo.toml').write_text('[package]\nname="independent"\n')
            scope = select(root, ['docs/formats/f3d.md', 'crates/independent/src/lib.rs'])
            self.assertTrue(scope['rust'])
            self.assertTrue(scope['layout'])

    def test_fuzz_follows_the_fuzz_crate_dependencies(self):
        self.assertTrue(select(ROOT, ['crates/cadmpeg-codec-f3d/src/lib.rs'])['fuzz'])
        self.assertFalse(select(ROOT, ['crates/cadmpeg-registry/src/lib.rs'])['fuzz'])

    def test_codec_family_helper_and_facade_share_single_scope(self):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            (root / 'Cargo.toml').write_text(
                '[workspace]\nmembers=["crates/*"]\nexclude=["crates/cadmpeg-fuzz"]\n'
            )
            manifests = {
                'cadmpeg-f3d-native': '[package]\nname="cadmpeg-f3d-native"\n',
                'cadmpeg-codec-f3d': (
                    '[package]\nname="cadmpeg-codec-f3d"\n'
                    '[dependencies]\ncadmpeg-f3d-native={path="../cadmpeg-f3d-native"}\n'
                ),
                'cadmpeg-registry': (
                    '[package]\nname="cadmpeg-registry"\n'
                    '[dependencies]\ncadmpeg-codec-f3d={path="../cadmpeg-codec-f3d"}\n'
                ),
                'cadmpeg': (
                    '[package]\nname="cadmpeg"\n'
                    '[dependencies]\ncadmpeg-registry={path="../cadmpeg-registry"}\n'
                ),
                'cadmpeg-fuzz': (
                    '[dependencies]\ncadmpeg-f3d-native={path="../cadmpeg-f3d-native"}\n'
                ),
            }
            for name, text in manifests.items():
                package = root / 'crates' / name
                package.mkdir(parents=True)
                (package / 'Cargo.toml').write_text(text)
            expected = ['cadmpeg', 'cadmpeg-codec-f3d', 'cadmpeg-f3d-native', 'cadmpeg-registry']
            with patch.dict(
                ci_codec_families.CODEC_FAMILIES,
                {'f3d': ('cadmpeg-codec-f3d', 'cadmpeg-f3d-native')},
                clear=True,
            ):
                for path in (
                    'crates/cadmpeg-f3d-native/src/lib.rs',
                    'crates/cadmpeg-codec-f3d/src/lib.rs',
                ):
                    with self.subTest(path=path):
                        scope = select(root, [path])
                        self.assertEqual(scope['codec_scope'], ['f3d'])
                        self.assertEqual(scope['packages'], expected)
                        self.assertEqual(scope['test_shards'], ['codec', 'CLI'])
                        self.assertTrue(scope['fuzz'])

                # A non-codec fuzz dependent of a helper crate clears `codec_scope`.
                shared = root / 'crates' / 'shared'
                shared.mkdir(parents=True)
                (shared / 'Cargo.toml').write_text(
                    '[package]\nname="shared"\n'
                    '[dependencies]\ncadmpeg-f3d-native={path="../cadmpeg-f3d-native"}\n'
                )
                (root / 'crates' / 'cadmpeg-fuzz' / 'Cargo.toml').write_text(
                    '[dependencies]\nshared={path="../shared"}\n'
                )
                widened = select(root, ['crates/cadmpeg-f3d-native/src/lib.rs'])
                self.assertEqual(widened['codec_scope'], [])
                self.assertEqual(widened['test_shards'], ['workspace'])
                self.assertTrue(widened['fuzz'])

    def test_package_checker_and_exclude_edits_scope_packaging_tiers(self):
        checker = select(ROOT, ['scripts/check-crate-package.py'])
        self.assertFalse(checker['full'])
        self.assertFalse(checker['rust'])
        self.assertTrue(checker['static'])
        self.assertTrue(checker['package_check'])
        self.assertTrue(checker['package_verify'])

        checker_test = select(ROOT, ['scripts/test_check_crate_package.py'])
        self.assertFalse(checker_test['full'])
        self.assertFalse(checker_test['rust'])
        self.assertTrue(checker_test['package_check'])
        self.assertFalse(checker_test['package_verify'])

        routine = select(ROOT, ['crates/cadmpeg-codec-f3d/src/lib.rs'])
        self.assertTrue(routine['package_check'])
        self.assertFalse(routine['package_verify'])

        manifest_rel = 'crates/cadmpeg-codec-f3d/Cargo.toml'
        head_text = (ROOT / manifest_rel).read_text()
        unchanged_excl = select(ROOT, [manifest_rel], base_manifests={manifest_rel: head_text})
        self.assertTrue(unchanged_excl['package_check'])
        self.assertFalse(unchanged_excl['package_verify'])

        changed_excl = select(
            ROOT,
            [manifest_rel],
            base_manifests={manifest_rel: head_text.replace('tests/golden/**', 'tests/other/**')},
        )
        self.assertTrue(changed_excl['package_check'])
        self.assertTrue(changed_excl['package_verify'])

        no_base = select(ROOT, [manifest_rel])
        self.assertTrue(no_base['package_verify'])

        lint_body, lint_if = ci_job('lint')
        self.assertIn("needs.changes.outputs.package_check == 'true' && github.event.pull_request.draft != true", lint_if)
        self.assertIn("if: needs.changes.outputs.rust == 'true'", lint_body)
        self.assertIn("python3 scripts/check-crate-package.py package --skip-fetch", lint_body)
        self.assertIn("python3 scripts/check-crate-package.py check --skip-fetch --scope-non-golden-excludes", lint_body)


if __name__ == '__main__':
    unittest.main()
