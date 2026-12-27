#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Check the fuzz gate selects the targets that use a codec."""

import unittest
from pathlib import Path
from tempfile import TemporaryDirectory
from unittest.mock import patch

from scripts import ci_codec_families, ci_fuzz
from scripts.ci_fuzz import command, target_sources


class FuzzGateTests(unittest.TestCase):
    def test_nx_selects_harness_and_seed_generator(self):
        check = command(['nx'])
        self.assertIn('nx_geometry_points', check)
        self.assertIn('generate_comprehensive_seeds', check)
        self.assertNotIn('catia_b5', check)
        self.assertIn('--lib', check)

    def test_selected_target_required_features_are_enabled(self):
        check = command(['step'])
        self.assertIn('onshape_codec', check)
        features = check[check.index('--features') + 1].split(',')
        self.assertIn('step', features)
        self.assertIn('onshape', features)

    def test_shared_changes_keep_full_gate(self):
        self.assertIn('--all-targets', command([]))
        self.assertNotIn('--no-default-features', command([]))

    def test_codec_references_in_harness_modules_are_selected(self):
        self.assertIn('fcstd_xml', command(['freecad']))

    def test_harness_follows_nested_module_directories(self):
        with TemporaryDirectory() as folder:
            root = Path(folder) / 'fuzz_targets'
            (root / 'helper').mkdir(parents=True)
            (root / 'harness.rs').write_text('mod helper;\n')
            (root / 'helper.rs').write_text('pub(crate) mod child;\n')
            (root / 'helper' / 'child.rs').write_text('use cadmpeg_codec_iges::IgesCodec;\n')
            self.assertIn('cadmpeg_codec_iges', target_sources(root / 'harness.rs'))

    def test_inline_module_with_external_children_falls_back(self):
        with TemporaryDirectory() as folder:
            source = Path(folder) / 'harness.rs'
            source.write_text('mod outer {\n    mod child;\n}\n')
            with self.assertRaises(ValueError):
                target_sources(source)

    def test_unknown_feature_uses_full_gate(self):
        self.assertIn('--all-targets', command(['not-a-codec']))

    def test_unresolved_module_uses_full_gate(self):
        with patch('scripts.ci_fuzz.target_sources', side_effect=ValueError):
            self.assertIn('--all-targets', command(['inventor']))

    def test_codec_family_helper_identifier_selects_fuzz_target(self):
        with TemporaryDirectory() as folder:
            fuzz = Path(folder)
            targets = fuzz / 'fuzz_targets'
            targets.mkdir()
            (targets / 'helper_only.rs').write_text('use cadmpeg_f3d_native::ids::RecordId;\n')
            (targets / 'other.rs').write_text('use cadmpeg_codec_catia::CatiaCodec;\n')
            manifest = fuzz / 'Cargo.toml'
            manifest.write_text(
                '[features]\ndefault = []\nf3d = []\n'
                '[[bin]]\nname = "helper_only"\npath = "fuzz_targets/helper_only.rs"\n'
                '[[bin]]\nname = "other"\npath = "fuzz_targets/other.rs"\n'
            )
            with patch.object(ci_fuzz, 'FUZZ', fuzz), \
                    patch.object(ci_fuzz, 'MANIFEST', manifest), \
                    patch.dict(
                        ci_codec_families.CODEC_FAMILIES,
                        {'f3d': ('cadmpeg-codec-f3d', 'cadmpeg-f3d-native')},
                        clear=True,
                    ):
                check = command(['f3d'])
            self.assertIn('helper_only', check)
            self.assertNotIn('other', check)


if __name__ == '__main__':
    unittest.main()
