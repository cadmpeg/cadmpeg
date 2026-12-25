#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Unit tests for ``preflight_spec_wording.py``. These never run cargo."""

from __future__ import annotations

import importlib.util
import sys
import unittest
from pathlib import Path

SPEC = importlib.util.spec_from_file_location(
    "test_preflight", Path(__file__).with_name("test_preflight.py"))
assert SPEC and SPEC.loader
harness = importlib.util.module_from_spec(SPEC)
sys.modules[SPEC.name] = harness
SPEC.loader.exec_module(harness)
check = harness.load("preflight_spec_wording")


class Phrases(unittest.TestCase):
    def test_technical_terms_pass_and_provenance_is_flagged(self) -> None:
        lines = [(1, "The decoder projects each sample with a fallback."),
                 (2, "The reader and writer use the projection."),
                 (3, "An experiment observed the stored form."),
                 (4, "In the corpus every record stores 3.")]
        self.assertEqual([number for number, _, _ in check.flagged(lines, check.PHRASES)],
                         [3, 4])

    def test_pronouns_match_by_case(self) -> None:
        lines = [(1, "We store the angle in degrees."),
                 (2, "The flag marks our frame."),
                 (3, "A US-customary unit keeps its name."),
                 (4, "The energy is wE times the factor.")]
        self.assertEqual([number for number, _, _ in check.flagged(lines, check.PHRASES)], [1, 2])


class SpecWordingCheck(harness.FixtureCase):
    def setUp(self) -> None:
        super().setUp()
        self.repo.commit({"docs/formats/f3d.md": "# F3D\n",
                          "docs/formats/f3d-open-items.md": "# Open\n"})
        self.repo.branch()

    def test_provenance_sentence_warns(self) -> None:
        self.repo.commit({"docs/formats/f3d.md": "# F3D\n\nThe record was observed.\n"})
        results = harness.run_check(check, self.repo.context())
        self.assertEqual(harness.statuses(results), ["WARN"])
        self.assertIn("docs/formats/f3d.md:3: [observed]", results[0].details[0])

    def test_byte_semantics_pass(self) -> None:
        self.repo.commit({"docs/formats/f3d.md": "# F3D\n\nOffset 25 stores the frame sense.\n"})
        self.assertEqual(harness.statuses(harness.run_check(check, self.repo.context())), ["PASS"])

    def test_progress_wording_in_all_added_format_lines_warns(self) -> None:
        path = "docs/formats/f3d-open-items.md"
        lines = ["not yet", "do not yet", "for now", "currently", "TODO"]
        self.repo.commit({path: "# Open\n" + "\n".join(lines) + "\n"})
        results = harness.run_check(check, self.repo.context())
        self.assertEqual(harness.statuses(results), ["WARN"])
        self.assertEqual(len(results[0].details), len(lines))

    def test_progress_wording_in_an_open_item_file_warns(self) -> None:
        path = "docs/formats/f3d-open-items/1-records/DR-90.md"
        self.repo.commit({path: "### DR-90. Item\n\n**Question.** Not yet read.\n"})
        results = harness.run_check(check, self.repo.context())
        self.assertEqual(harness.statuses(results), ["WARN"])
        self.assertIn(f"{path}:3:", results[0].details[0])

    def test_unchanged_progress_wording_does_not_warn(self) -> None:
        path = "docs/formats/f3d.md"
        self.repo.commit({path: "# F3D\nCurrently unknown.\n"})
        self.repo.checkout("upstream")
        self.repo.git("merge", "-q", "topic")
        self.repo.checkout("topic")
        self.repo.commit({path: "# F3D\nCurrently unknown.\nOffset 1 stores `count`.\n"})
        self.assertEqual(harness.statuses(harness.run_check(check, self.repo.context())), ["PASS"])

    def test_open_items_are_not_specs(self) -> None:
        self.repo.commit({"docs/formats/f3d-open-items.md": "# Open\n\nThe decoder reads 0.\n"})
        self.assertEqual(harness.statuses(harness.run_check(check, self.repo.context())), ["PASS"])

    def test_spec_fragment_warns_on_provenance(self) -> None:
        path = "docs/formats/f3d/sketch.md"
        self.repo.commit({path: "# Sketch\n\nThe record was observed.\n"})
        results = harness.run_check(check, self.repo.context())
        self.assertEqual(harness.statuses(results), ["WARN"])
        self.assertIn(f"{path}:3: [observed]", results[0].details[0])

    def test_spec_fragment_warns_on_progress_wording(self) -> None:
        path = "docs/formats/f3d/sketch.md"
        self.repo.commit({path: "# Sketch\n\nCurrently unknown.\n"})
        results = harness.run_check(check, self.repo.context())
        self.assertEqual(harness.statuses(results), ["WARN"])
        self.assertIn(f"{path}:3:", results[0].details[0])

    def test_spec_fragment_byte_semantics_pass(self) -> None:
        path = "docs/formats/f3d/sketch.md"
        self.repo.commit({path: "# Sketch\n\nOffset 25 stores the frame sense.\n"})
        results = harness.run_check(check, self.repo.context())
        self.assertEqual(harness.statuses(results), ["PASS"])
        self.assertEqual(results[0].summary, "1 specification(s): no provenance wording")

    def test_flat_open_item_file_is_not_a_spec(self) -> None:
        path = "docs/formats/f3d-open-items/DR-90.md"
        self.repo.commit({path: "### DR-90. Item\n\n**Known.** The record was observed.\n"})
        results = harness.run_check(check, self.repo.context())
        self.assertEqual(harness.statuses(results), ["PASS"])
        self.assertEqual(results[0].summary, "no specification text changed")

    def test_cadir_specification_warns_on_provenance(self) -> None:
        self.repo.commit({"docs/cadir-v11.md": "# CADIR\n\nIn the corpus every scope stores a sketch.\n"})
        results = harness.run_check(check, self.repo.context())
        self.assertEqual(harness.statuses(results), ["WARN"])
        self.assertIn("docs/cadir-v11.md:3: [corpus]", results[0].details[0])

    def test_cadir_specification_states_decoder_contract(self) -> None:
        self.repo.commit({"docs/cad-ir.md": "# IR\n\nThe decoder states each pick it reads.\n"})
        results = harness.run_check(check, self.repo.context())
        self.assertEqual(harness.statuses(results), ["PASS"])
        self.assertEqual(results[0].summary, "1 specification(s): no provenance wording")

    def test_cadir_specification_progress_wording_warns(self) -> None:
        self.repo.commit({"docs/cadir-v11.md": "# CADIR\n\nThe writer currently skips it.\n"})
        self.assertEqual(harness.statuses(harness.run_check(check, self.repo.context())), ["WARN"])

    def test_other_docs_are_not_specs(self) -> None:
        self.repo.commit({"docs/cadir-v11-migration.md": "# Migration\n\nIn the corpus, for now.\n"})
        results = harness.run_check(check, self.repo.context())
        self.assertEqual(harness.statuses(results), ["PASS"])
        self.assertEqual(results[0].summary, "no specification text changed")

    def test_authoring_guide_is_not_a_specification(self) -> None:
        self.repo.commit({"docs/formats/README.md": "# Guide\n\nDo not write observed or for now.\n"})
        results = harness.run_check(check, self.repo.context())
        self.assertEqual(harness.statuses(results), ["PASS"])
        self.assertEqual(results[0].summary, "no specification text changed")


if __name__ == "__main__":
    unittest.main()
