#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Unit tests for ``preflight_open_items.py``. These never run cargo."""

from __future__ import annotations

import importlib.util
import io
import os
import sys
import tempfile
import unittest
from contextlib import redirect_stderr, redirect_stdout
from pathlib import Path
from unittest.mock import patch

SPEC = importlib.util.spec_from_file_location(
    "test_preflight", Path(__file__).with_name("test_preflight.py"))
assert SPEC and SPEC.loader
harness = importlib.util.module_from_spec(SPEC)
sys.modules[SPEC.name] = harness
SPEC.loader.exec_module(harness)
check = harness.load("preflight_open_items")

PATH = "docs/formats/f3d-open-items.md"
ITEM = "docs/formats/f3d-open-items/1-records/DR-90.md"
OTHER = "docs/formats/f3d-open-items/2-scopes/DR-90.md"


def document(*entries: str) -> str:
    text = "# Open items\n\n## 1. Records\n\n"
    for entry in entries:
        text += f"### {entry}\n\n**Question.** Why?\n\n"
    return text


def item(entry: str) -> str:
    return f"### {entry}\n\n**Question.** Why?\n"


class OpenItemsCheck(harness.FixtureCase):
    def setUp(self) -> None:
        super().setUp()
        self.repo.commit({PATH: document("DR-88. Old item", "DR-89. Another item")})
        self.repo.branch()
        self.pull_request("")

    def pull_request(self, number: str) -> None:
        environment = patch.dict(os.environ, {check.PR_ENV: number})
        environment.start()
        self.addCleanup(environment.stop)

    def results(self):
        return harness.run_check(check, self.repo.context())

    def test_new_free_id_passes(self) -> None:
        self.repo.commit({PATH: document("DR-88. Old item", "DR-89. Another item",
                                         "DR-90. Current revision")})
        self.assertEqual(harness.statuses(self.results()), ["PASS"])

    def test_id_taken_upstream_fails_with_next_free(self) -> None:
        self.repo.commit({PATH: document("DR-88. Old item", "DR-89. Another item",
                                         "DR-90. Current revision")})
        self.repo.checkout("upstream")
        self.repo.commit({PATH: document("DR-88. Old item", "DR-89. Another item",
                                         "DR-90. Sketch member component", "DR-91. Sense")})
        self.repo.checkout("topic")
        results = self.results()
        self.assertEqual(harness.statuses(results), ["FAIL"])
        self.assertIn("next free is DR-92", results[0].details[0])

    def test_duplicate_within_file_fails(self) -> None:
        self.repo.commit({PATH: document("DR-88. Old item", "DR-89. Another item",
                                         "DR-89. Again")})
        self.assertEqual(harness.statuses(self.results()), ["FAIL"])

    def test_same_item_already_upstream_passes(self) -> None:
        entries = ("DR-88. Old item", "DR-89. Another item", "DR-90. Shared")
        self.repo.commit({PATH: document(*entries)})
        self.repo.checkout("upstream")
        self.repo.commit({PATH: document(*entries)})
        self.repo.checkout("topic")
        self.assertEqual(harness.statuses(self.results()), ["PASS"])

    def test_next_free_keeps_zero_padding(self) -> None:
        self.assertEqual(check.next_free("GC", [("GC-01", "a", 1), ("GC-09A", "b", 2)]), "GC-10")

    def test_clean_merge_of_two_branches_taking_one_id_fails_the_tree(self) -> None:
        self.repo.commit({PATH: document("DR-90. Current revision", "DR-88. Old item",
                                         "DR-89. Another item")})
        self.repo.checkout("upstream")
        self.repo.commit({PATH: document("DR-88. Old item", "DR-89. Another item",
                                         "DR-90. Sense")})
        self.assertEqual(check.tree_findings(self.repo.root), [])
        self.repo.git("merge", "-q", "--no-edit", "topic")
        findings = check.tree_findings(self.repo.root)
        self.assertEqual(len(findings), 2)
        self.assertIn("DR-90 appears 2 times; next free is DR-91", findings[0])


    def test_new_item_file_with_a_free_id_passes(self) -> None:
        self.repo.commit({ITEM: item("DR-90. Current revision")})
        self.assertEqual(harness.statuses(self.results()), ["PASS"])

    def test_item_file_whose_id_upstream_takes_in_another_file_fails(self) -> None:
        self.repo.commit({ITEM: item("DR-90. Current revision")})
        self.repo.checkout("upstream")
        self.repo.commit({OTHER: item("DR-90. Sense")})
        self.repo.checkout("topic")
        results = self.results()
        self.assertEqual(harness.statuses(results), ["FAIL"])
        self.assertIn(f"collides with upstream's {OTHER}; next free is DR-91",
                      results[0].details[0])

    def test_item_file_not_named_by_its_id_fails(self) -> None:
        self.repo.commit({ITEM: item("DR-91. Misnamed")})
        results = self.results()
        self.assertEqual(harness.statuses(results), ["FAIL"])
        self.assertIn("an item file holds one item whose ID is its name (DR-90)",
                      results[0].details[0])

    def test_new_items_with_the_pull_request_number_pass(self) -> None:
        self.pull_request("3340")
        self.repo.commit({PATH: document("DR-88. Old item", "DR-89. Another item",
                                         "DR-3340. Current revision", "DR-3340A. Sense")})
        self.assertEqual(harness.statuses(self.results()), ["PASS"])

    def test_new_item_with_another_number_fails_with_the_claimed_id(self) -> None:
        self.pull_request("3340")
        self.repo.commit({PATH: document("DR-88. Old item", "DR-89. Another item",
                                         "DR-90. Current revision")})
        results = self.results()
        self.assertEqual(harness.statuses(results), ["FAIL"])
        self.assertIn("new item DR-90 \"Current revision\" takes the pull request number: "
                      "DR-3340, then DR-3340A", results[0].details[0])

    def test_existing_items_keep_their_ids(self) -> None:
        self.pull_request("3340")
        self.repo.commit({PATH: document("DR-88. Old item", "DR-89. Another item, edited")})
        self.assertEqual(harness.statuses(self.results()), ["PASS"])

    def test_new_item_file_with_another_number_fails(self) -> None:
        self.pull_request("3340")
        self.repo.commit({ITEM: item("DR-90. Current revision")})
        results = self.results()
        self.assertEqual(harness.statuses(results), ["FAIL"])
        self.assertIn("takes the pull request number: DR-3340", results[0].details[0])

    def test_pull_request_number_comes_from_the_environment(self) -> None:
        self.pull_request("3340")
        self.assertEqual(check.pr_number(self.repo.context()), 3340)
        self.pull_request("")
        self.assertIsNone(check.pr_number(self.repo.context()))

    def test_split_preserves_existing_base_ids_for_claim_check(self) -> None:
        self.pull_request("3340")
        self.repo.commit({
            PATH: "# Open items\n\n## 1. Records\n",
            "docs/formats/f3d-open-items/1-records/DR-88.md": item("DR-88. Old item"),
            "docs/formats/f3d-open-items/1-records/DR-89.md": item("DR-89. Another item"),
        })
        self.assertEqual(harness.statuses(self.results()), ["PASS"])

    def test_item_file_collides_with_upstream_inline_heading(self) -> None:
        self.repo.commit({ITEM: item("DR-90. Current revision")})
        self.repo.checkout("upstream")
        self.repo.commit({PATH: document("DR-88. Old item", "DR-89. Another item",
                                         "DR-90. Inline upstream", "DR-91. Extra")})
        self.repo.checkout("topic")
        results = self.results()
        self.assertEqual(harness.statuses(results), ["FAIL"])
        self.assertIn(f"collides with upstream's {PATH} \"Inline upstream\"; next free is DR-92",
                      results[0].details[0])

    def test_inline_doc_collides_with_upstream_item_file(self) -> None:
        self.repo.commit({PATH: document("DR-88. Old item", "DR-89. Another item",
                                         "DR-90. Inline topic")})
        self.repo.checkout("upstream")
        self.repo.commit({
            PATH: "# Open items\n\n## 1. Records\n",
            "docs/formats/f3d-open-items/1-records/DR-88.md": item("DR-88. Old item"),
            "docs/formats/f3d-open-items/1-records/DR-89.md": item("DR-89. Another item"),
            OTHER: item("DR-90. Split upstream"),
            "docs/formats/f3d-open-items/2-scopes/DR-91.md": item("DR-91. Extra"),
        })
        self.repo.checkout("topic")
        results = self.results()
        self.assertEqual(harness.statuses(results), ["FAIL"])
        self.assertIn(f"collides with upstream's {OTHER} \"Split upstream\"; next free is DR-92",
                      results[0].details[0])

    def test_inline_doc_and_item_file_duplicate_in_same_branch_fails(self) -> None:
        self.repo.commit({
            PATH: document("DR-88. Old item", "DR-89. Another item", "DR-90. Inline"),
            ITEM: item("DR-90. File copy"),
        })
        results = self.results()
        self.assertEqual(harness.statuses(results), ["FAIL", "FAIL"])
        joined = "\n".join(result.details[0] for result in results)
        self.assertIn("DR-90", joined)
        self.assertIn("next free is DR-91", joined)

    def test_inline_edit_of_base_item_file_keeps_base_id(self) -> None:
        self.repo.checkout("upstream")
        self.repo.commit({
            PATH: "# Open items\n\n## 1. Records\n",
            "docs/formats/f3d-open-items/1-records/DR-88.md": item("DR-88. Old item"),
        })
        self.repo.branch("inline-back")
        self.pull_request("3340")
        self.repo.commit({
            PATH: document("DR-88. Old item edited inline"),
            "docs/formats/f3d-open-items/1-records/DR-88.md": None,
        })
        self.assertEqual(harness.statuses(self.results()), ["PASS"])

    def test_item_already_in_split_upstream_skips_claim_check(self) -> None:
        self.pull_request("3340")
        self.repo.commit({PATH: document("DR-88. Old item", "DR-89. Another item",
                                         "DR-90. Shared")})
        self.repo.checkout("upstream")
        self.repo.commit({
            PATH: "# Open items\n\n## 1. Records\n",
            "docs/formats/f3d-open-items/1-records/DR-88.md": item("DR-88. Old item"),
            "docs/formats/f3d-open-items/1-records/DR-89.md": item("DR-89. Another item"),
            ITEM: item("DR-90. Shared"),
        })
        self.repo.checkout("topic")
        self.assertEqual(harness.statuses(self.results()), ["PASS"])

    def test_moving_item_between_sections_or_to_inline_keeps_base_id(self) -> None:
        self.repo.checkout("upstream")
        self.repo.commit({
            PATH: "# Open items\n\n## 1. Records\n",
            "docs/formats/f3d-open-items/1-records/DR-88.md": item("DR-88. Old item"),
        })
        self.repo.branch("postsplit")
        self.pull_request("3340")
        self.repo.commit({
            "docs/formats/f3d-open-items/1-records/DR-88.md": None,
            "docs/formats/f3d-open-items/2-scopes/DR-88.md": item("DR-88. Moved item"),
        })
        self.assertEqual(harness.statuses(self.results()), ["PASS"])


class TreeCheck(unittest.TestCase):
    def setUp(self) -> None:
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.root = Path(directory.name)
        (self.root / "docs/formats").mkdir(parents=True)

    def write(self, path: str, *entries: str) -> None:
        (self.root / path).write_text(document(*entries), encoding="utf-8")

    def test_repeat_is_reported_at_each_heading(self) -> None:
        self.write(PATH, "DR-88. Old item", "DR-89. Another item", "DR-89. Again")
        findings = check.tree_findings(self.root)
        self.assertEqual(len(findings), 2)
        self.assertTrue(findings[0].startswith(f"{PATH}:"))
        self.assertIn("DR-89 appears 2 times; next free is DR-90", findings[0])

    def test_one_id_in_two_documents_passes(self) -> None:
        self.write(PATH, "DR-88. Old item")
        self.write("docs/formats/asm-open-items.md", "DR-88. Old item")
        self.assertEqual(check.tree_findings(self.root), [])

    def test_suffixed_ids_are_distinct(self) -> None:
        self.write(PATH, "DR-88. Old item", "DR-88A. Part")
        self.assertEqual(check.tree_findings(self.root), [])

    def test_other_documents_are_not_read(self) -> None:
        self.write("docs/formats/f3d.md", "DR-88. Old item", "DR-88. Again")
        self.assertEqual(check.tree_findings(self.root), [])

    def test_main_fails_on_a_repeat_with_the_fix(self) -> None:
        self.write(PATH, "DR-88. Old item", "DR-88. Again")
        errors = io.StringIO()
        with patch.object(check, "ROOT", self.root), redirect_stderr(errors):
            self.assertEqual(check.main(), 1)
        self.assertIn("appears 2 times", errors.getvalue())
        self.assertIn("fix: renumber", errors.getvalue())

    def test_main_passes_on_unique_ids(self) -> None:
        self.write(PATH, "DR-88. Old item", "DR-89. Another item")
        output = io.StringIO()
        with patch.object(check, "ROOT", self.root), redirect_stdout(output):
            self.assertEqual(check.main(), 0)
        self.assertEqual(output.getvalue(), "open-item IDs: ok\n")


    def put(self, path: str, text: str) -> None:
        file = self.root / path
        file.parent.mkdir(parents=True, exist_ok=True)
        file.write_text(text, encoding="utf-8")

    def test_an_item_file_repeating_a_document_id_is_reported(self) -> None:
        self.write(PATH, "DR-88. Old item", "DR-89. Another item")
        self.put("docs/formats/f3d-open-items/1-records/DR-89.md", item("DR-89. Again"))
        findings = check.tree_findings(self.root)
        self.assertEqual(len(findings), 2)
        self.assertIn("DR-89 appears 2 times; next free is DR-90", findings[1])
        self.assertTrue(findings[1].startswith("docs/formats/f3d-open-items/1-records/DR-89.md:1:"))

    def test_one_id_in_two_section_folders_is_reported(self) -> None:
        self.write(PATH, "DR-88. Old item")
        self.put(ITEM, item("DR-90. One"))
        self.put(OTHER, item("DR-90. Two"))
        self.assertEqual(len(check.tree_findings(self.root)), 2)

    def test_an_item_file_with_two_items_is_reported(self) -> None:
        self.write(PATH, "DR-88. Old item")
        self.put(ITEM, item("DR-90. One") + "\n" + item("DR-91. Two"))
        findings = check.tree_findings(self.root)
        self.assertIn("found DR-90, DR-91", findings[0])

    def test_item_files_with_unique_ids_pass(self) -> None:
        self.write(PATH, "DR-88. Old item")
        self.put(ITEM, item("DR-90. One"))
        self.put("docs/formats/f3d-open-items/2-scopes/DR-91.md", item("DR-91. Two"))
        self.assertEqual(check.tree_findings(self.root), [])

if __name__ == "__main__":
    unittest.main()
