#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Unit tests for the open-item citation check of ``check-doc-anchors.py``."""

from __future__ import annotations

import importlib.util
import io
import sys
import tempfile
import unittest
from contextlib import redirect_stdout
from pathlib import Path
from unittest.mock import patch

SCRIPT = Path(__file__).with_name("check-doc-anchors.py")
SPEC = importlib.util.spec_from_file_location("check_doc_anchors", SCRIPT)
assert SPEC and SPEC.loader
anchors = importlib.util.module_from_spec(SPEC)
sys.modules[SPEC.name] = anchors
SPEC.loader.exec_module(anchors)


def open_items(*headings: str) -> str:
    text = "# Open items\n\n## 1. Records\n\n"
    for heading in headings:
        text += f"### {heading}\n\n**Question.** Why?\n\n**Known.** A.\n\n**Need.** B.\n\n"
    return text


class CitationCheck(unittest.TestCase):
    def setUp(self) -> None:
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.docs = Path(directory.name)
        patcher = patch.object(anchors, "DOCS", self.docs)
        patcher.start()
        self.addCleanup(patcher.stop)
        self.write("f3d-open-items.md", open_items("DR-88. Old item", "AS-01. Shared prefix"))
        self.write("sldprt-open-items.md", open_items("AS-02. Assembly"))

    def write(self, name: str, text: str) -> None:
        (self.docs / name).write_text(text, encoding="utf-8")

    def findings(self) -> list[str]:
        return anchors.check_citations(sorted(self.docs.glob("*.md")))

    def test_cited_heading_passes(self) -> None:
        self.write("f3d.md", "# F3D\n\nOpen item DR-88 holds the role. UTF-8 names.\n")
        self.assertEqual(self.findings(), [])

    def test_dangling_citation_fails_with_file_and_line(self) -> None:
        self.write("f3d.md", "# F3D\n\nOpen item DR-89 holds the role.\n")
        self.assertEqual(
            self.findings(), ["f3d.md:3: DR-89 names no item heading in f3d-open-items.md"]
        )

    def test_companion_document_cites_its_format(self) -> None:
        self.write("f3d-coverage.md", "See DR-90.\n")
        self.assertEqual(
            self.findings(),
            ["f3d-coverage.md:1: DR-90 names no item heading in f3d-open-items.md"],
        )

    def test_item_cites_a_sibling_item(self) -> None:
        self.write(
            "f3d-open-items.md",
            open_items("DR-88. Old item", "AS-01. Shared prefix") + "**Note.** See DR-91.\n",
        )
        self.assertEqual(len(self.findings()), 1)
        self.assertIn("DR-91 names no item heading", self.findings()[0])

    def test_named_document_on_the_line_is_the_target(self) -> None:
        self.write("f3d.md", "See `sldprt-open-items.md` AS-02 and AS-01 in `f3d-open-items.md`.\n")
        self.assertEqual(self.findings(), [])
        self.write("f3d.md", "See `sldprt-open-items.md` AS-01.\n")
        self.assertEqual(
            self.findings(), ["f3d.md:1: AS-01 names no item heading in sldprt-open-items.md"]
        )

    def test_document_without_own_items_cites_the_one_it_names(self) -> None:
        self.write("protein.md", "Read [`f3d-open-items.md`](f3d-open-items.md).\n\nDR-92 holds it.\n")
        self.assertEqual(
            self.findings(), ["protein.md:3: DR-92 names no item heading in f3d-open-items.md"]
        )

    def test_former_id_names_a_deleted_item(self) -> None:
        self.write("f3d.md", "The former DR-12 question is tracked in DR-88.\n")
        self.assertEqual(self.findings(), [])

    def test_deleting_sole_heading_of_a_prefix_fails(self) -> None:
        self.write("asm-open-items.md", open_items("GC-01. Other prefix"))
        self.write("asm.md", "# ASM\n\nSee HS-01.\n")
        self.assertEqual(
            self.findings(),
            ["asm.md:3: HS-01 names no item heading in asm-open-items.md"],
        )

    def test_non_item_token_ftc_in_catia_open_items_passes(self) -> None:
        self.write(
            "catia-open-items.md",
            open_items("GC-01. Item") + "**Known.** FTC-07 has one FBB group.\n",
        )
        self.assertEqual(self.findings(), [])

    def test_main_fails_on_a_dangling_citation(self) -> None:
        self.write("f3d.md", "Open item DR-89 holds the role.\n")
        output = io.StringIO()
        with redirect_stdout(output):
            self.assertEqual(anchors.main(["check-doc-anchors.py"]), 1)
        self.assertIn("f3d.md:1: DR-89 names no item heading", output.getvalue())


    def item_file(self, relative: str, heading: str, *fields: str) -> Path:
        path = self.docs / relative
        path.parent.mkdir(parents=True, exist_ok=True)
        body = "".join(f"\n**{field}.** A.\n" for field in fields)
        path.write_text(f"### {heading}\n{body}", encoding="utf-8")
        return path

    def test_an_item_file_is_a_heading_of_its_document(self) -> None:
        self.item_file("f3d-open-items/1-records/DR-90.md", "DR-90. New item",
                       "Question", "Known", "Need")
        self.write("f3d.md", "# F3D\n\nOpen item DR-90 holds the role.\n")
        self.assertEqual(self.findings(), [])

    def test_an_item_file_cites_its_own_document_first(self) -> None:
        cited = self.item_file("sldprt-open-items/1-records/AS-03.md", "AS-03. New item",
                               "Question", "Known", "Need")
        cited.write_text(cited.read_text(encoding="utf-8") + "\nSee AS-02 and AS-04.\n",
                         encoding="utf-8")
        self.assertEqual(
            anchors.check_citations([cited]),
            ["sldprt-open-items/1-records/AS-03.md:9: AS-04 names no item heading "
             "in sldprt-open-items.md"],
        )

    def test_an_item_file_gets_the_schema_check_under_its_path(self) -> None:
        path = self.item_file("sldprt-open-items/1-records/AS-03.md", "AS-03. New item",
                              "Question", "Known")
        self.assertEqual(
            anchors.check(path),
            ["sldprt-open-items/1-records/AS-03.md:1: AS-03 missing **Need.**"],
        )

    def test_main_checks_item_files(self) -> None:
        self.item_file("sldprt-open-items/1-records/AS-03.md", "AS-03. New item", "Question")
        output = io.StringIO()
        with redirect_stdout(output):
            self.assertEqual(anchors.main(["check-doc-anchors.py"]), 1)
        self.assertIn("AS-03.md:1: AS-03 missing **Known.**, **Need.**", output.getvalue())

    def spec_fragment(self, relative: str, text: str) -> Path:
        path = self.docs / relative
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text, encoding="utf-8")
        return path

    def test_split_spec_fragments_fold_into_parent_section(self) -> None:
        self.write(
            "f3d.md",
            "### 3.1 Index\n\n**`index_rec`** starts here.\n\n### 3.2 Tail\n\n**`tail_rec`**\n",
        )
        self.spec_fragment(
            "f3d/a-assembly.md",
            "# Assembly\n\n### 3.1 Assembly\n\n#### Assembly operands\n\n**`asm_op`** body.\n",
        )
        self.spec_fragment(
            "f3d/b-sketch.md",
            "### 3.1 Sketch\n\n**`sketch_rec`** body.\n",
        )
        oi = self.docs / "f3d-open-items.md"
        oi.write_text(
            open_items("DR-88. Item")
            + "**Note.** `f3d.md` §3.1 `asm_op`, `f3d.md` §3.1 `sketch_rec`, "
            + "`f3d.md` §3.1 `index_rec`, `f3d/b-sketch.md` §3.1 `sketch_rec`.\n",
            encoding="utf-8",
        )
        self.assertEqual(anchors.check(oi), [])

    def test_subpath_reference_checks_only_named_fragment(self) -> None:
        self.write("f3d.md", "### 3.1 Index\n")
        self.spec_fragment("f3d/a-assembly.md", "### 3.1 Assembly\n\n**`asm_op`** body.\n")
        self.spec_fragment("f3d/b-sketch.md", "### 3.1 Sketch\n\n**`sketch_rec`** body.\n")
        oi = self.docs / "f3d-open-items.md"
        oi.write_text(
            open_items("DR-88. Item") + "**Note.** `f3d/b-sketch.md` §3.1 `asm_op`.\n",
            encoding="utf-8",
        )
        self.assertEqual(
            anchors.check(oi),
            ["f3d-open-items.md:13: f3d/b-sketch.md §3.1 'asm_op' selects 0 paragraphs; expected 1"],
        )

    def test_subpath_line_reference_is_rejected(self) -> None:
        oi = self.docs / "f3d-open-items.md"
        oi.write_text(
            open_items("DR-88. Item") + "**Note.** See `f3d/b-sketch.md:12`.\n",
            encoding="utf-8",
        )
        self.assertEqual(
            anchors.check(oi),
            [
                "f3d-open-items.md:13: line reference `f3d/b-sketch.md:12`; "
                "cite the section number and the paragraph start instead"
            ],
        )

    def test_repeated_section_appends_instead_of_overwriting(self) -> None:
        self.write("f3d.md", "### 3.1 Index\n\n**`shared_rec`** first.\n")
        self.spec_fragment(
            "f3d/a-assembly.md",
            "### 3.1 Assembly\n\n**`shared_rec`** second.\n",
        )
        oi = self.docs / "f3d-open-items.md"
        oi.write_text(
            open_items("DR-88. Item") + "**Note.** `f3d.md` §3.1 `shared_rec`.\n",
            encoding="utf-8",
        )
        self.assertEqual(
            anchors.check(oi),
            ["f3d-open-items.md:13: f3d.md §3.1 'shared_rec' selects 2 paragraphs; expected 1"],
        )

    def test_fragment_subheading_before_numbered_heading_fails(self) -> None:
        self.write("f3d.md", "### 3.1 Index\n")
        self.spec_fragment("f3d/bad.md", "# Bad\n\n#### Orphan\n\n**`orphan`** body.\n")
        output = io.StringIO()
        with redirect_stdout(output):
            self.assertEqual(anchors.main(["check-doc-anchors.py"]), 1)
        self.assertIn(
            "f3d/bad.md:3: unnumbered heading before first numbered section heading in spec fragment",
            output.getvalue(),
        )

    def test_fragment_citations_resolve_against_parent_open_items(self) -> None:
        self.write("f3d.md", "### 3.1 Index\n")
        self.spec_fragment(
            "f3d/sketch.md",
            "### 3.1 Sketch\n\nSee DR-88 and DR-99.\n",
        )
        output = io.StringIO()
        with redirect_stdout(output):
            self.assertEqual(anchors.main(["check-doc-anchors.py"]), 1)
        self.assertIn(
            "f3d/sketch.md:3: DR-99 names no item heading in f3d-open-items.md",
            output.getvalue(),
        )


if __name__ == "__main__":
    unittest.main()
