#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Unit tests for scripts/check-corpus-budget.py."""

from __future__ import annotations

import importlib.util
import tempfile
import unittest
from pathlib import Path

MODULE_PATH = Path(__file__).resolve().parent / "check-corpus-budget.py"
SPEC = importlib.util.spec_from_file_location("check_corpus_budget", MODULE_PATH)
assert SPEC is not None and SPEC.loader is not None
check_corpus_budget = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(check_corpus_budget)


class CheckCorpusBudgetTests(unittest.TestCase):
    def test_within_budget_passes(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            corpus = Path(tmp)
            (corpus / "f3d").mkdir()
            (corpus / "f3d" / "small.f3d").write_bytes(b"a" * 100)
            count, total, errors = check_corpus_budget.check_corpus_budget(
                corpus, max_total_bytes=1024, max_file_bytes=256, grandfathered={}
            )
            self.assertEqual((count, total, errors), (1, 100, []))

    def test_new_file_over_limit_fails(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            corpus = Path(tmp)
            (corpus / "f3d").mkdir()
            (corpus / "f3d" / "big.f3d").write_bytes(b"a" * 300)
            _, _, errors = check_corpus_budget.check_corpus_budget(
                corpus, max_total_bytes=1024, max_file_bytes=256, grandfathered={}
            )
            self.assertTrue(any("exceeds per-file budget" in e for e in errors), errors)

    def test_grandfathered_file_allowed_up_to_ceiling(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            corpus = Path(tmp)
            (corpus / "f3d").mkdir()
            (corpus / "f3d" / "legacy.f3d").write_bytes(b"a" * 300)
            _, _, errors = check_corpus_budget.check_corpus_budget(
                corpus,
                max_total_bytes=1024,
                max_file_bytes=256,
                grandfathered={"f3d/legacy.f3d": 300},
            )
            self.assertEqual(errors, [])

            (corpus / "f3d" / "legacy.f3d").write_bytes(b"a" * 301)
            _, _, growth_errors = check_corpus_budget.check_corpus_budget(
                corpus,
                max_total_bytes=1024,
                max_file_bytes=256,
                grandfathered={"f3d/legacy.f3d": 300},
            )
            self.assertTrue(any("grandfathered ceiling" in e for e in growth_errors), growth_errors)

    def test_stale_grandfathered_entry_fails(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            corpus = Path(tmp)
            _, _, errors = check_corpus_budget.check_corpus_budget(
                corpus,
                max_total_bytes=1024,
                max_file_bytes=256,
                grandfathered={"f3d/deleted.f3d": 300},
            )
            self.assertTrue(any("stale entry" in e for e in errors), errors)

    def test_total_budget_exceeded_fails(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            corpus = Path(tmp)
            (corpus / "f3d").mkdir()
            (corpus / "f3d" / "a.f3d").write_bytes(b"a" * 200)
            (corpus / "f3d" / "b.f3d").write_bytes(b"b" * 200)
            _, _, errors = check_corpus_budget.check_corpus_budget(
                corpus, max_total_bytes=350, max_file_bytes=256, grandfathered={}
            )
            self.assertTrue(any("total size" in e for e in errors), errors)


if __name__ == "__main__":
    unittest.main()
