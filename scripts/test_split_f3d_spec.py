#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Unit tests for ``split-f3d-spec.py``. These use temp git repos and never run cargo."""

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
    "split_f3d_spec", Path(__file__).with_name("split-f3d-spec.py"))
assert SPEC and SPEC.loader
tool = importlib.util.module_from_spec(SPEC)
sys.modules[SPEC.name] = tool
SPEC.loader.exec_module(tool)

SPEC_DOC = "docs/formats/f3d.md"
TOML_DOC = "docs/layouts/f3d.toml"
LAYOUT_DOC = "docs/layouts/f3d.md"
ASM_DOC = "docs/formats/asm.md"
OPEN_ITEM = "docs/formats/f3d-open-items/1-test/DR-10.md"

SAMPLE_FRAGS = (
    ("01-alpha.md", "Alpha", "Alpha one."),
    ("02-beta.md", "Beta", "Beta one."),
)


def make_mono(alpha_blocks: list[str], beta_blocks: list[str], *, pre: str = "", post: str = "") -> str:
    head = pre or "# F3D Spec\n\n## 1. Container\n\nIntro."
    tail = post or "### 3.2 Materials\n\nMaterials body.\n"
    body = "\n\n".join([*alpha_blocks, *beta_blocks])
    return f"{head}\n\n### 3.1 Design metadata\n\n{body}\n\n{tail}"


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


class SplitSpecTests(unittest.TestCase):
    def setUp(self) -> None:
        self.repo = Repo()
        self.addCleanup(self.repo.close)
        self.orig_fragments = tool.FRAGMENTS
        self.orig_titles = tool.FRAGMENT_TITLES
        tool.FRAGMENTS = SAMPLE_FRAGS
        tool.FRAGMENT_TITLES = {name: title for name, title, _ in SAMPLE_FRAGS}
        self.addCleanup(self._restore)

    def _restore(self) -> None:
        tool.FRAGMENTS = self.orig_fragments
        tool.FRAGMENT_TITLES = self.orig_titles

    def run_tool(self, *, check: bool = False) -> tuple[int, str, str]:
        out, err = io.StringIO(), io.StringIO()
        with redirect_stdout(out), redirect_stderr(err):
            code = tool.run(self.repo.root, check=check)
        return code, out.getvalue(), err.getvalue()

    def _base_files(self) -> dict[str, str]:
        return {
            LAYOUT_DOC: "# Layout\n",
            ASM_DOC: "# ASM\n",
            OPEN_ITEM: "### DR-10. Item\n",
            TOML_DOC: (
                '[[record]]\nname = "outside"\nanchor = "Outside [ref](../layouts/f3d.md)"\n\n'
                '[[record]]\nname = "alpha_tail"\nanchor = "Alpha [tail](../layouts/f3d.md#t)"\n'
            ),
            SPEC_DOC: make_mono(
                [
                    "Alpha one. See [beta](#beta-details) and [item](f3d-open-items/1-test/DR-10.md).",
                    "Alpha [tail](../layouts/f3d.md#t) sits here.",
                    "Alpha end.",
                ],
                [
                    "Beta one. See [asm](asm.md).",
                    "#### Beta details\n\nBeta end.",
                ],
                post="### 3.2 Materials\n\nOutside [ref](../layouts/f3d.md).\n",
            ),
        }

    def test_fresh_split_rewrites_links_and_toml_and_is_idempotent(self) -> None:
        self.repo.commit(self._base_files())

        code, out, err = self.run_tool(check=True)
        self.assertEqual(code, 1)
        self.assertIn("would write", out)
        self.assertIn("1 layout anchor rewrite(s)", err)

        code, out, err = self.run_tool()
        self.assertEqual(code, 0, err)
        self.assertIn("rewrote 1 layout anchor(s)", out)

        alpha = (self.repo.root / "docs/formats/f3d/01-alpha.md").read_text()
        self.assertTrue(alpha.startswith("### 3.1 Design metadata: Alpha\n"))
        self.assertIn("02-beta.md#beta-details", alpha)
        self.assertIn("../f3d-open-items/1-test/DR-10.md", alpha)
        self.assertIn("../../layouts/f3d.md#t", alpha)

        beta = (self.repo.root / "docs/formats/f3d/02-beta.md").read_text()
        self.assertTrue(beta.startswith("### 3.1 Design metadata: Beta\n"))
        self.assertIn("../asm.md", beta)

        spec = (self.repo.root / SPEC_DOC).read_text()
        self.assertIn("[Alpha](f3d/01-alpha.md)", spec)
        self.assertIn("[Beta](f3d/02-beta.md)", spec)

        toml = (self.repo.root / TOML_DOC).read_text()
        self.assertIn('anchor = "Outside [ref](../layouts/f3d.md)"', toml)
        self.assertIn('anchor = "Alpha [tail](../../layouts/f3d.md#t)"', toml)

        code, out, err = self.run_tool(check=True)
        self.assertEqual(code, 0, err)
        self.assertIn("ok (2 fragments)", out)

    def _setup_merge_scenario(
        self,
        pr_alpha: list[str],
        pr_beta: list[str],
        *,
        pr_toml_extra: str = "",
        pr_post: str = "### 3.2 Materials\n\nOutside [ref](../layouts/f3d.md).\n",
        main_extra_beta: str | None = None,
    ) -> None:
        self.repo.commit(self._base_files())
        self.repo.git("checkout", "-q", "-b", "pr")
        files = {
            SPEC_DOC: make_mono(pr_alpha, pr_beta, post=pr_post),
        }
        if pr_toml_extra:
            files[TOML_DOC] = self._base_files()[TOML_DOC] + "\n" + pr_toml_extra
        self.repo.commit(files, "pr edits")

        self.repo.git("checkout", "-q", "main")
        self.assertEqual(self.run_tool()[0], 0)
        if main_extra_beta:
            beta_path = self.repo.root / "docs/formats/f3d/02-beta.md"
            beta_path.write_text(beta_path.read_text() + "\n" + main_extra_beta + "\n")
        self.repo.git("add", "-A")
        self.repo.git("commit", "-q", "-m", "split f3d §3.1")

    def test_additive_merge_applies_interior_delta_and_rewrites_new_toml_anchor(self) -> None:
        self._setup_merge_scenario(
            [
                "Alpha one. See [beta](#beta-details) and [item](f3d-open-items/1-test/DR-10.md).",
                "Alpha inserted [new](../layouts/f3d.md#n) paragraph.",
                "Alpha [tail](../layouts/f3d.md#t) sits here.",
                "Alpha end.",
            ],
            [
                "Beta one. See [asm](asm.md).",
                "#### Beta details\n\nBeta end.",
            ],
            pr_toml_extra='[[record]]\nname = "alpha_new"\nanchor = "Alpha inserted [new](../layouts/f3d.md#n)"\n',
            pr_post="### 3.2 Materials\n\nOutside [ref](../layouts/f3d.md).\n\nPR materials addition.\n",
            main_extra_beta="Main beta addition.",
        )

        self.repo.git("checkout", "-q", "pr")
        merge = self.repo.git("merge", "--no-commit", "--no-ff", "main", check=False)
        self.assertNotEqual(merge.returncode, 0)

        code, out, err = self.run_tool(check=True)
        self.assertEqual(code, 1, err)
        self.assertIn("would write docs/formats/f3d/01-alpha.md", out)
        self.assertIn("would write docs/layouts/f3d.toml", out)

        code, out, err = self.run_tool()
        self.assertEqual(code, 0, err)

        alpha = (self.repo.root / "docs/formats/f3d/01-alpha.md").read_text()
        self.assertIn("Alpha inserted [new](../../layouts/f3d.md#n) paragraph.", alpha)
        beta = (self.repo.root / "docs/formats/f3d/02-beta.md").read_text()
        self.assertIn("Main beta addition.", beta)
        spec = (self.repo.root / SPEC_DOC).read_text()
        self.assertIn("PR materials addition.", spec)
        self.assertIn("[Alpha](f3d/01-alpha.md)", spec)
        toml = (self.repo.root / TOML_DOC).read_text()
        self.assertIn('anchor = "Alpha inserted [new](../../layouts/f3d.md#n)"', toml)
        self.assertIn('anchor = "Outside [ref](../layouts/f3d.md)"', toml)

        code, out, err = self.run_tool(check=True)
        self.assertEqual(code, 0, err)
        self.assertIn("ok (2 fragments)", out)

    def test_additive_merge_reverse_direction_works(self) -> None:
        self._setup_merge_scenario(
            [
                "Alpha one. See [beta](#beta-details) and [item](f3d-open-items/1-test/DR-10.md).",
                "Alpha [tail](../layouts/f3d.md#t) edited.",
                "Alpha end.",
            ],
            [
                "Beta one. See [asm](asm.md).",
                "#### Beta details\n\nBeta end.",
            ],
        )
        self.repo.git("checkout", "-q", "main")
        merge = self.repo.git("merge", "--no-commit", "--no-ff", "pr", check=False)
        self.assertNotEqual(merge.returncode, 0)

        code, _, err = self.run_tool()
        self.assertEqual(code, 0, err)
        alpha = (self.repo.root / "docs/formats/f3d/01-alpha.md").read_text()
        self.assertIn("Alpha [tail](../../layouts/f3d.md#t) edited.", alpha)

    def test_refuses_ambiguous_cross_family_boundary_insertion(self) -> None:
        self._setup_merge_scenario(
            [
                "Alpha one. See [beta](#beta-details) and [item](f3d-open-items/1-test/DR-10.md).",
                "Alpha [tail](../layouts/f3d.md#t) sits here.",
                "Alpha end.",
                "Inserted right on boundary.",
            ],
            [
                "Beta one. See [asm](asm.md).",
                "#### Beta details\n\nBeta end.",
            ],
        )
        self.repo.git("checkout", "-q", "pr")
        self.repo.git("merge", "--no-commit", "--no-ff", "main", check=False)

        code, _, err = self.run_tool()
        self.assertEqual(code, 1)
        self.assertIn("ambiguous cross-family boundary insertion", err)
        self.assertIn("01-alpha.md", err)
        self.assertIn("02-beta.md", err)

    def test_refuses_conflicting_edit_when_split_side_changed_paragraph(self) -> None:
        self._setup_merge_scenario(
            [
                "Alpha one. See [beta](#beta-details) and [item](f3d-open-items/1-test/DR-10.md).",
                "Alpha [tail](../layouts/f3d.md#t) PR edit.",
                "Alpha end.",
            ],
            [
                "Beta one. See [asm](asm.md).",
                "#### Beta details\n\nBeta end.",
            ],
        )
        self.repo.git("checkout", "-q", "main")
        alpha_path = self.repo.root / "docs/formats/f3d/01-alpha.md"
        alpha_path.write_text(alpha_path.read_text().replace("sits here.", "main edit."))
        self.repo.git("add", "-A")
        self.repo.git("commit", "-q", "-m", "main edits alpha tail")

        self.repo.git("checkout", "-q", "pr")
        self.repo.git("merge", "--no-commit", "--no-ff", "main", check=False)

        code, _, err = self.run_tool()
        self.assertEqual(code, 1)
        self.assertIn("conflicts with split-side edit or deletion", err)


if __name__ == "__main__":
    unittest.main()
