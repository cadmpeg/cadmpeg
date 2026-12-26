#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Unit tests for ``split-f3d-open-items.py``. These use temp git repos and never run cargo."""

from __future__ import annotations

import importlib.util
import io
import subprocess
import sys
import tempfile
import unittest
from contextlib import redirect_stderr, redirect_stdout
from pathlib import Path

SPEC = importlib.util.spec_from_file_location(
    "split_f3d_open_items", Path(__file__).with_name("split-f3d-open-items.py"))
assert SPEC and SPEC.loader
tool = importlib.util.module_from_spec(SPEC)
sys.modules[SPEC.name] = tool
SPEC.loader.exec_module(tool)

DOC = "docs/formats/f3d-open-items.md"
SPEC_DOC = "docs/formats/f3d.md"
LAYOUT_DOC = "docs/layouts/f3d.md"
SEC1 = "1-container-header-and-design-records"
SEC2 = "2-external-references"


def mono_doc(items_by_section: dict[str, list[str]], preamble: str | None = None) -> str:
    head = preamble or (
        "# Autodesk Fusion 360 `.f3d`: Open Items\n\n"
        "Intro text.\n\n"
        "This document uses ASD-STE100 Simplified Technical English."
    )
    parts = [head]
    for sec_heading, entries in items_by_section.items():
        parts.append(sec_heading)
        for entry in entries:
            parts.append(entry.rstrip())
    return "\n\n".join(parts) + "\n"


def item_block(item_id: str, title: str, body: str = "**Question.** Why?\n\n**Known.** Fact.\n\n**Need.** Save.") -> str:
    return f"### {item_id}. {title}\n\n{body}\n"


class Repo:
    def __init__(self) -> None:
        self.tmp = tempfile.TemporaryDirectory()
        self.root = Path(self.tmp.name)
        self.git("init", "-q", "-b", "main")
        self.git("config", "user.name", "Test")
        self.git("config", "user.email", "test@example.invalid")
        self.git("config", "commit.gpgsign", "false")

    def close(self) -> None:
        self.tmp.cleanup()

    def git(self, *args: str, check: bool = True) -> subprocess.CompletedProcess[str]:
        return subprocess.run(
            ["git", *args], cwd=self.root, capture_output=True, text=True, check=check
        )

    def write(self, files: dict[str, str]) -> None:
        for rel, text in files.items():
            path = self.root / rel
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text(text, encoding="utf-8")

    def commit(self, files: dict[str, str], message: str = "commit") -> None:
        self.write(files)
        self.git("add", "-A")
        self.git("commit", "-q", "-m", message)


class SplitTests(unittest.TestCase):
    def setUp(self) -> None:
        self.repo = Repo()
        self.addCleanup(self.repo.close)

    def run_tool(self, *, check: bool = False) -> tuple[int, str, str]:
        out, err = io.StringIO(), io.StringIO()
        with redirect_stdout(out), redirect_stderr(err):
            code = tool.run(self.repo.root, check=check)
        return code, out.getvalue(), err.getvalue()

    def test_fresh_split_rewrites_links_and_is_idempotent(self) -> None:
        self.repo.commit({
            LAYOUT_DOC: "# Layout\n",
            DOC: mono_doc({
                "## 1. Container, header, and design records": [
                    item_block("DR-10", "First item", "**Known.** See [layout](../layouts/f3d.md#foo)."),
                    item_block("DR-460", "Chamfer set flag of class version 0"),
                ],
                "## 2. External references": [
                    item_block("DR-20", "External item", "**Known.** See [layout](../layouts/f3d.md)."),
                ],
            }),
            SPEC_DOC: (
                "See [DR-10](f3d-open-items.md#dr-10-first-item) and "
                "[DR-460](f3d-open-items.md#dr-460-stale-slug-name) and "
                "[DR-20](f3d-open-items.md#dr-20-external-item).\n"
            ),
        })

        code, out, err = self.run_tool(check=True)
        self.assertEqual(code, 1)
        self.assertIn("would write", out)

        code, out, err = self.run_tool()
        self.assertEqual(code, 0, err)
        self.assertIn("rewrote 3 link(s)", out)

        dr10 = (self.repo.root / f"docs/formats/f3d-open-items/{SEC1}/DR-10.md").read_text()
        self.assertIn("../../../layouts/f3d.md#foo", dr10)
        dr20 = (self.repo.root / f"docs/formats/f3d-open-items/{SEC2}/DR-20.md").read_text()
        self.assertIn("../../../layouts/f3d.md", dr20)

        spec = (self.repo.root / SPEC_DOC).read_text()
        self.assertIn(f"[DR-10](f3d-open-items/{SEC1}/DR-10.md)", spec)
        self.assertIn(f"[DR-460](f3d-open-items/{SEC1}/DR-460.md)", spec)
        self.assertIn(f"[DR-20](f3d-open-items/{SEC2}/DR-20.md)", spec)

        code, out, err = self.run_tool(check=True)
        self.assertEqual(code, 0, err)
        self.assertIn("ok (3 items)", out)

    def test_refuses_duplicate_ids_and_unresolved_anchors(self) -> None:
        self.repo.write({
            DOC: mono_doc({
                "## 1. Container, header, and design records": [
                    item_block("DR-10", "One"),
                    item_block("DR-10", "Two"),
                ],
            }),
        })
        code, _, err = self.run_tool()
        self.assertEqual(code, 1)
        self.assertIn("duplicate open-item ID DR-10", err)

        self.repo.write({
            DOC: mono_doc({
                "## 1. Container, header, and design records": [
                    item_block("DR-10", "One"),
                ],
            }),
            SPEC_DOC: "See [DR-999](f3d-open-items.md#dr-999-missing).\n",
        })
        code, _, err = self.run_tool()
        self.assertEqual(code, 1)
        self.assertIn("unresolved open-item anchor #dr-999-missing", err)
        # Atomic: DOC must remain untouched after unresolved anchor failure.
        self.assertIn("### DR-10.", (self.repo.root / DOC).read_text())

    def test_refuses_collision_with_existing_item_file(self) -> None:
        self.repo.write({
            DOC: mono_doc({
                "## 1. Container, header, and design records": [
                    item_block("DR-10", "Inline version"),
                ],
            }),
            f"docs/formats/f3d-open-items/{SEC1}/DR-10.md": item_block("DR-10", "File version"),
        })
        code, _, err = self.run_tool()
        self.assertEqual(code, 1)
        self.assertIn("collision on DR-10", err)

    def _setup_split_vs_open_pr(self) -> None:
        self.repo.commit({
            LAYOUT_DOC: "# Layout\n",
            DOC: mono_doc({
                "## 1. Container, header, and design records": [
                    item_block("DR-10", "Unchanged"),
                    item_block("DR-11", "To edit on PR"),
                    item_block("DR-12", "To delete on PR"),
                    item_block("DR-13", "To delete on main"),
                ],
            }),
            SPEC_DOC: "Header.\n\nKeep DR-10: [DR-10](f3d-open-items.md#dr-10-unchanged).\n",
        })
        # Create open PR branch from pre-split base.
        self.repo.git("checkout", "-q", "-b", "pr")
        self.repo.commit({
            DOC: mono_doc({
                "## 1. Container, header, and design records": [
                    item_block("DR-10", "Unchanged"),
                    item_block("DR-11", "Edited on PR", "**Known.** Updated with [l](../layouts/f3d.md)."),
                    item_block("DR-13", "To delete on main"),
                    item_block("DR-99", "Added on PR"),
                ],
            }),
            SPEC_DOC: (
                "Header.\n\nKeep DR-10: [DR-10](f3d-open-items.md#dr-10-unchanged).\n"
                "New: [DR-99](f3d-open-items.md#dr-99-added-on-pr).\n"
            ),
        })
        # Split on main and resolve DR-13.
        self.repo.git("checkout", "-q", "main")
        code, _, err = self.run_tool()
        self.assertEqual(code, 0, err)
        (self.repo.root / f"docs/formats/f3d-open-items/{SEC1}/DR-13.md").unlink()
        self.repo.git("add", "-A")
        self.repo.git("commit", "-q", "-m", "split and resolve DR-13")

    def test_additive_merge_pr_merges_main_preserves_deletes_and_rewrites_links(self) -> None:
        self._setup_split_vs_open_pr()
        self.repo.git("checkout", "-q", "pr")
        merge = self.repo.git("merge", "--no-commit", "--no-ff", "main", check=False)
        self.assertNotEqual(merge.returncode, 0)

        code, out, err = self.run_tool(check=True)
        self.assertEqual(code, 1, err)
        self.assertIn(f"would delete docs/formats/f3d-open-items/{SEC1}/DR-12.md", out)

        code, out, err = self.run_tool()
        self.assertEqual(code, 0, err)
        self.assertIn("deleted 1", out)

        base_dir = self.repo.root / f"docs/formats/f3d-open-items/{SEC1}"
        self.assertTrue((base_dir / "DR-10.md").is_file())
        self.assertIn("../../../layouts/f3d.md", (base_dir / "DR-11.md").read_text())
        self.assertFalse((base_dir / "DR-12.md").exists(), "PR deletion must not be resurrected")
        self.assertFalse((base_dir / "DR-13.md").exists(), "main deletion must not be resurrected")
        self.assertTrue((base_dir / "DR-99.md").is_file())

        spec = (self.repo.root / SPEC_DOC).read_text()
        self.assertIn(f"[DR-99](f3d-open-items/{SEC1}/DR-99.md)", spec)
        self.assertNotIn("f3d-open-items.md#", spec)

    def test_additive_merge_reverse_direction_works(self) -> None:
        self._setup_split_vs_open_pr()
        self.repo.git("checkout", "-q", "main")
        merge = self.repo.git("merge", "--no-commit", "--no-ff", "pr", check=False)
        self.assertNotEqual(merge.returncode, 0)

        code, _, err = self.run_tool()
        self.assertEqual(code, 0, err)
        base_dir = self.repo.root / f"docs/formats/f3d-open-items/{SEC1}"
        self.assertIn("Edited on PR", (base_dir / "DR-11.md").read_text())
        self.assertFalse((base_dir / "DR-12.md").exists())
        self.assertFalse((base_dir / "DR-13.md").exists())
        self.assertTrue((base_dir / "DR-99.md").is_file())

    def test_additive_merge_refuses_modify_and_delete_collisions(self) -> None:
        self.repo.commit({
            DOC: mono_doc({
                "## 1. Container, header, and design records": [
                    item_block("DR-10", "Base"),
                    item_block("DR-11", "Base"),
                ],
            }),
        })
        self.repo.git("checkout", "-q", "-b", "pr")
        self.repo.commit({
            DOC: mono_doc({
                "## 1. Container, header, and design records": [
                    item_block("DR-10", "PR edit"),
                ],
            }),
        })
        self.repo.git("checkout", "-q", "main")
        self.assertEqual(self.run_tool()[0], 0)
        self.repo.write({
            f"docs/formats/f3d-open-items/{SEC1}/DR-10.md": item_block("DR-10", "Main edit"),
            f"docs/formats/f3d-open-items/{SEC1}/DR-11.md": item_block("DR-11", "Main edit"),
        })
        self.repo.git("add", "-A")
        self.repo.git("commit", "-q", "-m", "main edits")

        self.repo.git("checkout", "-q", "pr")
        self.repo.git("merge", "--no-commit", "--no-ff", "main", check=False)
        code, _, err = self.run_tool()
        self.assertEqual(code, 1)
        self.assertIn("modify/modify collision on DR-10", err)
        self.assertIn("delete/modify collision on DR-11", err)

    def test_additive_merge_refuses_add_add_and_modify_delete_collisions(self) -> None:
        self.repo.commit({
            DOC: mono_doc({
                "## 1. Container, header, and design records": [
                    item_block("DR-10", "Base"),
                ],
            }),
        })
        self.repo.git("checkout", "-q", "-b", "pr")
        self.repo.commit({
            DOC: mono_doc({
                "## 1. Container, header, and design records": [
                    item_block("DR-10", "PR edit"),
                    item_block("DR-99", "PR new"),
                ],
            }),
        })
        self.repo.git("checkout", "-q", "main")
        self.assertEqual(self.run_tool()[0], 0)
        (self.repo.root / f"docs/formats/f3d-open-items/{SEC1}/DR-10.md").unlink()
        self.repo.write({
            f"docs/formats/f3d-open-items/{SEC1}/DR-99.md": item_block("DR-99", "Main new"),
        })
        self.repo.git("add", "-A")
        self.repo.git("commit", "-q", "-m", "main delete and add")

        self.repo.git("checkout", "-q", "pr")
        self.repo.git("merge", "--no-commit", "--no-ff", "main", check=False)
        code, _, err = self.run_tool()
        self.assertEqual(code, 1)
        self.assertIn("modify/delete collision on DR-10", err)
        self.assertIn("add/add collision on DR-99", err)


if __name__ == "__main__":
    unittest.main()
