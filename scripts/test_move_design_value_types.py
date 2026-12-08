#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Unit tests for ``move-design-value-types.py``."""

from __future__ import annotations

import importlib.util
import sys
import tempfile
import unittest
from pathlib import Path

SCRIPT = Path(__file__).with_name("move-design-value-types.py")
SPEC = importlib.util.spec_from_file_location("move_design_value_types", SCRIPT)
assert SPEC and SPEC.loader
mover = importlib.util.module_from_spec(SPEC)
sys.modules[SPEC.name] = mover
SPEC.loader.exec_module(mover)

CODEC = mover.roots_for(Path("crates/cadmpeg-codec-demo/src/lib.rs"))
IR_FILE = Path("crates/cadmpeg-ir/src/features/sweeps.rs")
IR = mover.roots_for(IR_FILE)


def codec(text: str) -> str:
    return mover.rewrite(text, CODEC)


def ir(text: str, path: Path = IR_FILE) -> str:
    return mover.rewrite(text, IR, mover.module_of(path))


class RewriteTest(unittest.TestCase):
    def test_a_use_tree_names_each_moved_leaf_by_its_home(self) -> None:
        self.assertEqual(
            codec("use cadmpeg_ir::features::{geometry::FinitePoint3, FeatureId, Feature};\n"),
            "use cadmpeg_ir::{design::ids::FeatureId, features::Feature, units::FinitePoint3};\n",
        )

    def test_a_qualified_path_names_the_home(self) -> None:
        self.assertEqual(
            codec("let id = cadmpeg_ir::sketches::SketchId::mint(text);\n"),
            "let id = cadmpeg_ir::design::ids::SketchId::mint(text);\n",
        )

    def test_a_root_reexport_names_the_home(self) -> None:
        self.assertEqual(
            codec("use cadmpeg_ir::{FeatureId, Model};\n"),
            "use cadmpeg_ir::{Model, design::ids::FeatureId};\n",
        )

    def test_an_alias_and_a_nested_item_survive(self) -> None:
        self.assertEqual(
            codec("use cadmpeg_ir::spreadsheets::serialization::Dimensions as Dims;\n"),
            "use cadmpeg_ir::design::spreadsheet::serialization::Dimensions as Dims;\n",
        )

    def test_a_repeated_import_in_one_block_is_dropped(self) -> None:
        text = (
            "use cadmpeg_ir::units::FinitePoint3;\n"
            "use cadmpeg_ir::features::geometry::FinitePoint3;\n"
        )
        self.assertEqual(codec(text), "use cadmpeg_ir::units::FinitePoint3;\n")

    def test_imports_in_separate_bodies_are_kept(self) -> None:
        text = (
            "fn a() {\n    use cadmpeg_ir::features::geometry::FinitePoint3;\n}\n"
            "fn b() {\n    use cadmpeg_ir::features::geometry::FinitePoint3;\n}\n"
        )
        self.assertEqual(codec(text).count("use cadmpeg_ir::units::FinitePoint3;"), 2)

    def test_braces_in_strings_and_comments_do_not_open_blocks(self) -> None:
        text = (
            'const OPEN: &str = "{";\n// }\n'
            "fn a() {\n    use cadmpeg_ir::features::geometry::FinitePoint3;\n}\n"
            "fn b() {\n    let _ = '{';\n    use cadmpeg_ir::features::geometry::FinitePoint3;\n}\n"
        )
        self.assertEqual(codec(text).count("use cadmpeg_ir::units::FinitePoint3;"), 2)

    def test_super_and_child_paths_in_the_ir_resolve_to_the_home(self) -> None:
        self.assertEqual(
            ir("use super::geometry::{FeatureCircularArc, FinitePoint3};\n"),
            "use super::geometry::FeatureCircularArc;\nuse crate::units::FinitePoint3;\n",
        )
        self.assertEqual(
            ir("use selections::{FaceSelection, NonEmptyMembers};\n",
               Path("crates/cadmpeg-ir/src/features.rs")),
            "use selections::FaceSelection;\nuse crate::members::NonEmptyMembers;\n",
        )

    def test_an_import_of_an_item_that_moved_into_the_importer_is_dropped(self) -> None:
        self.assertEqual(
            ir("use crate::features::geometry::FiniteVector3;\nuse crate::math::Point3;\n",
               Path("crates/cadmpeg-ir/src/units.rs")),
            "use crate::math::Point3;\n",
        )

    def test_a_path_outside_the_crate_is_left_alone(self) -> None:
        text = "use other::features::FeatureId;\nlet x = crate::features::FeatureId::mint(s);\n"
        self.assertEqual(codec(text), text)

    def test_a_rewrite_is_idempotent(self) -> None:
        once = codec("use cadmpeg_ir::features::{geometry::FinitePoint3, FeatureId};\n")
        self.assertEqual(codec(once), once)


class LocalMoveTest(unittest.TestCase):
    LOCAL = {"features::PrincipalPlane": "classification::PrincipalPlane"}

    def local(self, text: str, path: str) -> str:
        relative = Path(path)
        return mover.rewrite(text, mover.roots_for(relative), mover.module_of(relative), self.LOCAL)

    def test_a_type_moved_into_the_reading_codec_is_named_from_its_crate(self) -> None:
        self.assertEqual(
            self.local("use cadmpeg_ir::features::{PrincipalPlane, Feature};\n"
                       "let p = cadmpeg_ir::features::PrincipalPlane::Top;\n",
                       "crates/cadmpeg-codec-demo/src/history/classify.rs"),
            "use crate::classification::PrincipalPlane;\nuse cadmpeg_ir::features::Feature;\n"
            "let p = crate::classification::PrincipalPlane::Top;\n",
        )

    def test_the_defining_module_drops_its_import(self) -> None:
        self.assertEqual(
            self.local("use cadmpeg_ir::features::PrincipalPlane;\nuse crate::records::Feature;\n",
                       "crates/cadmpeg-codec-demo/src/classification.rs"),
            "use crate::records::Feature;\n",
        )

    def test_the_moves_belong_to_one_crate(self) -> None:
        self.assertEqual(mover.local_for(Path("crates/cadmpeg-codec-step/src/lib.rs")), {})
        self.assertIn("features::PrincipalPlane",
                      mover.local_for(Path("crates/cadmpeg-codec-sldprt/src/lib.rs")))


class SourcesTest(unittest.TestCase):
    def test_sources_under_root_skip_target_and_hidden_directories(self) -> None:
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            for relative in ("src/lib.rs", "nested/src/lib.rs", "target/out.rs",
                             "nested/target/out.rs", ".hidden/lib.rs"):
                (root / relative).parent.mkdir(parents=True, exist_ok=True)
                (root / relative).write_text("")
            found = [path.relative_to(root).as_posix() for path in mover.sources(root)]
        self.assertEqual(found, ["nested/src/lib.rs", "src/lib.rs"])


class CensusTest(unittest.TestCase):
    def test_census_counts_old_paths(self) -> None:
        counts = mover.census(
            "use cadmpeg_ir::features::FeatureId;\nlet p = cadmpeg_ir::sketches::SketchId::mint(s);\n",
            CODEC,
        )
        self.assertEqual(counts["features::FeatureId"], 1)
        self.assertEqual(counts["sketches::SketchId"], 1)


if __name__ == "__main__":
    unittest.main()
