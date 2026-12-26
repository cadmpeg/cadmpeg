#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Unit tests for ``release-notes.py``."""

from __future__ import annotations

import importlib.util
import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

SCRIPT = Path(__file__).with_name("release-notes.py")
SPEC = importlib.util.spec_from_file_location("release_notes", SCRIPT)
assert SPEC and SPEC.loader
notes = importlib.util.module_from_spec(SPEC)
sys.modules[SPEC.name] = notes
SPEC.loader.exec_module(notes)

SHA = "a" * 40


def record(sha: str, author: str, subject: str) -> str:
    return f"{sha}\x1f{author}\x1f{subject}\x1e\n"


def pull(number: int, sha: str, body: str | None, login: str, typename: str = "User") -> dict:
    return {
        "number": number,
        "body": body,
        "mergeCommit": {"oid": sha},
        "author": {"__typename": typename, "login": login},
    }


class ParseCommits(unittest.TestCase):
    def test_counts_dependency_updates_and_skips_other_bots(self) -> None:
        log = (
            record("1" * 40, "raykholo", "f3d: decode prologues (#479)")
            + record("2" * 40, "dependabot[bot]", "build(deps): bump syn (#358)")
            + record("3" * 40, "cadmpeg-release-bot[bot]", "Bump workspace version to 0.6.7")
            + record("4" * 40, "pcurve", "inventor: pass feature to lookup")
        )
        changes, dependency_updates = notes.parse_commits(log)
        self.assertEqual(dependency_updates, 1)
        self.assertEqual([change.sha for change in changes], ["1" * 40, "4" * 40])
        self.assertEqual([change.number for change in changes], [479, None])

    def test_empty_log_has_no_changes(self) -> None:
        self.assertEqual(notes.parse_commits(""), ([], 0))


class PreviousRelease(unittest.TestCase):
    TAGS = ["v0.6.12", "v0.7.8", "v0.7.10", "v0.7.9", "v0.8.0-rc.1", "v0.8.0", "vendor", "v1.0"]

    def test_takes_the_next_lower_version_not_the_nearest_ancestor(self) -> None:
        self.assertEqual(notes.previous_release("v0.7.10", self.TAGS), "v0.7.9")
        self.assertEqual(notes.previous_release("v0.7.8", self.TAGS), "v0.6.12")

    def test_a_pre_release_precedes_its_release(self) -> None:
        self.assertEqual(notes.previous_release("v0.8.0", self.TAGS), "v0.8.0-rc.1")
        self.assertEqual(notes.previous_release("v0.8.0-rc.1", self.TAGS), "v0.7.10")

    def test_rewriting_old_notes_ignores_later_releases(self) -> None:
        self.assertEqual(notes.previous_release("v0.7.9", self.TAGS), "v0.7.8")

    def test_the_first_release_or_a_non_release_tag_refuses(self) -> None:
        for tag in ("v0.6.12", "vendor"):
            with self.subTest(tag=tag), self.assertRaises(SystemExit):
                notes.previous_release(tag, self.TAGS)


class ApplyGithub(unittest.TestCase):
    def test_takes_the_pull_request_merged_as_the_commit(self) -> None:
        change = notes.Change(SHA, "f3d: x")
        commit = {
            "author": {"user": {"__typename": "User", "login": "committer"}},
            "associatedPullRequests": {
                "nodes": [pull(7, "b" * 40, "other", "other"), pull(8, SHA, "body", "author")]
            },
        }
        notes.apply_github(change, commit)
        self.assertEqual((change.number, change.body, change.login), (8, "body", "author"))

    def test_falls_back_to_the_commit_author_without_a_merged_pull_request(self) -> None:
        change = notes.Change(SHA, "f3d: x (#9)", number=9)
        commit = {
            "author": {"user": {"__typename": "User", "login": "committer"}},
            "associatedPullRequests": {"nodes": [pull(7, "b" * 40, "other", "other")]},
        }
        notes.apply_github(change, commit)
        self.assertEqual((change.number, change.body, change.login), (9, "", "committer"))

    def test_null_body_and_bot_author_leave_no_note_or_login(self) -> None:
        change = notes.Change(SHA, "x")
        commit = {
            "author": {"user": None},
            "associatedPullRequests": {"nodes": [pull(8, SHA, None, "copilot", typename="Bot")]},
        }
        notes.apply_github(change, commit)
        self.assertEqual((change.body, change.login), ("", None))

    def test_unknown_commit_keeps_the_subject_number(self) -> None:
        change = notes.Change(SHA, "x (#5)", number=5)
        notes.apply_github(change, None)
        self.assertEqual((change.number, change.login), (5, None))

    def test_a_rewritten_commit_takes_the_merged_pull_request_its_subject_names(self) -> None:
        change = notes.Change(SHA, "f3d: x (#9)", number=9)
        commit = {
            "author": {"user": {"__typename": "User", "login": "committer"}},
            "associatedPullRequests": {"nodes": [pull(9, "b" * 40, "other", "other")]},
        }
        numbered = {
            "__typename": "PullRequest",
            "number": 9,
            "body": "## Breaking change\n- Drop `--x`.\n",
            "mergedAt": "2026-01-01T00:00:00Z",
            "author": {"__typename": "User", "login": "author"},
        }
        notes.apply_github(change, commit, numbered)
        self.assertEqual((change.number, change.login), (9, "author"))
        self.assertEqual(notes.breaking_notes(change.body), ["Drop `--x`."])

    def test_the_associated_pull_request_wins_over_the_subject_number(self) -> None:
        change = notes.Change(SHA, "f3d: x (#9)", number=9)
        commit = {"author": None, "associatedPullRequests": {"nodes": [pull(8, SHA, "body", "a")]}}
        numbered = {"__typename": "PullRequest", "number": 9, "body": "other", "mergedAt": "t"}
        notes.apply_github(change, commit, numbered)
        self.assertEqual((change.number, change.body), (8, "body"))

    def test_an_issue_or_open_pull_request_the_subject_names_is_not_taken(self) -> None:
        commit = {
            "author": {"user": {"__typename": "User", "login": "committer"}},
            "associatedPullRequests": {"nodes": []},
        }
        for numbered in (
            {"__typename": "Issue"},
            {"__typename": "PullRequest", "number": 9, "body": "b", "mergedAt": None},
            None,
        ):
            change = notes.Change(SHA, "f3d: x (#9)", number=9)
            notes.apply_github(change, commit, numbered)
            self.assertEqual((change.body, change.login), ("", "committer"))

    def test_bot_suffixed_login_is_not_a_contributor(self) -> None:
        self.assertIsNone(notes.login_of({"__typename": "User", "login": "helper[bot]"}))


class GraphqlData(unittest.TestCase):
    def test_a_subject_number_that_names_nothing_is_no_error(self) -> None:
        output = (
            '{"data": {"repository": {"c0": null, "p0": null}}, "errors": '
            '[{"type": "NOT_FOUND", "path": ["repository", "p0"], "message": "m"}]}'
        )
        self.assertIsNone(notes.graphql_data(output, "", "p")["repository"]["p0"])

    def test_every_other_error_refuses(self) -> None:
        for output in (
            '{"data": {"repository": {"c0": null}}, "errors": '
            '[{"type": "NOT_FOUND", "path": ["repository", "c0"], "message": "m"}]}',
            '{"data": null, "errors": [{"type": "RATE_LIMITED", "message": "m"}]}',
            "",
        ):
            with self.assertRaises(RuntimeError):
                notes.graphql_data(output, "HTTP 502", "p")


class Fragments(unittest.TestCase):
    def test_breaking_bullets_with_continuations_ignoring_comments_and_other_headings(self) -> None:
        texts = [
            "### Fixed\n\n- Ignored fix.\n<!-- - hidden -->\n### Breaking\n\n- Drop `--x`.\n  Continued.\n",
            "- Unheaded.\n\n### Breaking changes\n\nProse is no note.\n* Change `y`.\n### Added\n- Ignored add.\n",
        ]
        self.assertEqual(
            notes.fragment_breaking_notes(texts),
            ["Drop `--x`. Continued.", "Change `y`."],
        )

    def test_a_fragment_without_breaking_bullets_gives_no_notes(self) -> None:
        self.assertEqual(notes.fragment_breaking_notes(["### Fixed\n- Fix.\n", "### Breaking\n\nProse only.\n"]), [])

    def test_highlights_variants_and_order_across_fragments(self) -> None:
        texts = [
            "### Added\n- Ignored.\n\n### Highlights\n\n- First.\n\n### Fixed\n- Ignored.\n",
            "### highlight\n\n- Second.\n",
            "## HIGHLIGHTS ##\n\n- Third.\n\n### Breaking\n- Ignored here.\n\n## Next\n- Out.\n",
        ]
        self.assertEqual(
            notes.fragment_highlights(texts),
            ["- First.", "- Second.", "- Third.\n\n### Breaking\n- Ignored here."],
        )

    def test_highlights_preserve_markdown_and_strip_comments_and_extra_blanks(self) -> None:
        text = (
            "<!--\n### Highlights\n- Commented out.\n-->\n"
            "### Highlights\n\n\n"
            "Intro paragraph.\n\n\n"
            "- Top bullet.\n"
            "  Continuation line.\n"
            "  - Nested bullet.\n\n"
            "<!-- inline comment -->"
            "#### Subheading\n\n"
            "```markdown\n"
            "# Not a heading\n\n\n"
            "### Breaking\n"
            "- Not a breaking note.\n"
            "```\n\n\n"
            "### Changed\n- Ignored.\n"
        )
        expected = (
            "Intro paragraph.\n\n"
            "- Top bullet.\n"
            "  Continuation line.\n"
            "  - Nested bullet.\n\n"
            "#### Subheading\n\n"
            "```markdown\n"
            "# Not a heading\n\n\n"
            "### Breaking\n"
            "- Not a breaking note.\n"
            "```"
        )
        self.assertEqual(notes.fragment_highlights([text]), [expected])
        self.assertEqual(notes.fragment_breaking_notes([text]), [])

    def test_highlights_auto_closes_unclosed_code_fence(self) -> None:
        text = "### Highlights\n\n```sh\ncadmpeg check part.step\n"
        self.assertEqual(
            notes.fragment_highlights([text]),
            ["```sh\ncadmpeg check part.step\n```"],
        )

    def test_highlights_empty_or_comment_only_gives_no_blocks(self) -> None:
        texts = [
            "### Highlights\n\n<!-- hidden -->\n\n### Fixed\n- Fix.\n",
            "### Highlight\n\n   \n",
        ]
        self.assertEqual(notes.fragment_highlights(texts), [])

    def test_highlights_subheading_does_not_leak_into_breaking_notes(self) -> None:
        text = (
            "### Highlights\n\n"
            "Summary.\n\n"
            "#### Breaking\n\n"
            "- Highlight detail, not a breaking bullet.\n\n"
            "```markdown\n"
            "### Breaking\n"
            "- Fenced, not a breaking bullet.\n"
            "```\n\n"
            "### Breaking\n\n"
            "- Real breaking bullet.\n"
        )
        self.assertEqual(notes.fragment_breaking_notes([text]), ["Real breaking bullet."])
        self.assertEqual(
            notes.fragment_highlights([text]),
            [
                "Summary.\n\n"
                "#### Breaking\n\n"
                "- Highlight detail, not a breaking bullet.\n\n"
                "```markdown\n"
                "### Breaking\n"
                "- Fenced, not a breaking bullet.\n"
                "```"
            ],
        )

    def test_indented_fence_markers_follow_commonmark_rules(self) -> None:
        text = (
            "### Highlights\n\n"
            "```markdown\n"
            "    ```\n"
            "### Breaking\n"
            "- Fake breaking bullet.\n"
            "```\n\n"
            "### Breaking\n\n"
            "- Real breaking bullet.\n"
        )
        self.assertEqual(notes.fragment_breaking_notes([text]), ["Real breaking bullet."])
        self.assertEqual(
            notes.fragment_highlights([text]),
            [
                "```markdown\n"
                "    ```\n"
                "### Breaking\n"
                "- Fake breaking bullet.\n"
                "```"
            ],
        )
        indented_open = "### Highlights\n\n    ```sh\n### Breaking\n- After indented code.\n"
        self.assertEqual(notes.fragment_breaking_notes([indented_open]), ["After indented code."])
        self.assertEqual(notes.fragment_highlights([indented_open]), ["    ```sh"])

    def test_list_marker_fences_close_cleanly_at_container_exit(self) -> None:
        closed_list = (
            "### Highlights\n\n"
            "- ```sh\n"
            "  echo ok\n"
            "  ```\n"
            "1. ```sh\n"
            "   echo two\n"
            "   ```\n\n"
            "### Breaking\n\n"
            "- Real breaking.\n"
        )
        self.assertEqual(notes.fragment_breaking_notes([closed_list]), ["Real breaking."])
        self.assertIsNone(notes.open_fence(notes.fragment_highlights([closed_list])[0]))
        unclosed_list = (
            "### Highlights\n\n"
            "- ```sh\n"
            "  echo open\n\n"
            "### Breaking\n\n"
            "- Real breaking.\n"
        )
        highlights = notes.fragment_highlights([unclosed_list])
        self.assertEqual(highlights, ["- ```sh\n  echo open\n  ```"])
        self.assertIsNone(notes.open_fence(highlights[0]))
        self.assertEqual(notes.fragment_breaking_notes([unclosed_list]), ["Real breaking."])

    def test_comments_do_not_corrupt_fenced_or_inline_code(self) -> None:
        text = (
            "### Highlights\n\n"
            "Inline `<!--` stays literal.\n\n"
            "```html\n"
            "<!--\n"
            "```\n"
            "<!-- real comment -->\n"
            "### Breaking\n\n"
            "- Real breaking bullet.\n"
        )
        self.assertEqual(
            notes.fragment_highlights([text]),
            ["Inline `<!--` stays literal.\n\n```html\n<!--\n```"],
        )
        self.assertEqual(notes.fragment_breaking_notes([text]), ["Real breaking bullet."])

    def test_highlights_preserve_hard_breaks_and_trailing_code_spaces(self) -> None:
        text = "### Highlights\n\nLine one  \nLine two.\n\n```txt\ncode   \n```\n"
        self.assertEqual(
            notes.fragment_highlights([text]),
            ["Line one  \nLine two.\n\n```txt\ncode   \n```"],
        )

    def test_empty_atx_and_setext_headings_end_and_start_sections(self) -> None:
        empty_atx = (
            "### Highlights\n\nFirst.\n\n###\n\nOutside.\n\n"
            "### Breaking\n- Drop.\n##  \n- Ignored.\n"
            "### Breaking\n- Keep.\n### ###\n- Also ignored.\n"
        )
        self.assertEqual(notes.fragment_highlights([empty_atx]), ["First."])
        self.assertEqual(notes.fragment_breaking_notes([empty_atx]), ["Drop.", "Keep."])

        setext = (
            "Highlights\n"
            "----------\n\n"
            "Summary.\n\n"
            "- Bullet.\n"
            "  Continuation.\n"
            "---\n\n"
            "After thematic break.\n\n"
            "Breaking\n"
            "--------\n\n"
            "- Setext breaking.\n\n"
            "Next\n"
            "====\n\n"
            "- Ignored.\n"
        )
        self.assertEqual(
            notes.fragment_highlights([setext]),
            ["Summary.\n\n- Bullet.\n  Continuation.\n---\n\nAfter thematic break."],
        )
        self.assertEqual(notes.fragment_breaking_notes([setext]), ["Setext breaking."])

    def test_the_release_takes_only_the_fragments_it_adds(self) -> None:
        cwd = os.getcwd()
        with tempfile.TemporaryDirectory() as directory:
            os.chdir(directory)
            try:

                isolated = {**os.environ, "GIT_CONFIG_GLOBAL": os.devnull, "GIT_CONFIG_NOSYSTEM": "1"}

                def git(*args: str) -> None:
                    subprocess.run(
                        ["git", "-c", "user.name=Test", "-c", "user.email=test@example.invalid",
                         "-c", "commit.gpgsign=false", "-c", "tag.gpgsign=false", *args],
                        check=True,
                        stdout=subprocess.DEVNULL,
                        env=isolated,
                    )

                git("init", "-q")
                os.mkdir("changelog.d")
                Path("changelog.d/old.md").write_text("### Breaking\n- Old.\n")
                git("add", ".")
                git("commit", "-q", "-m", "one")
                git("tag", "v1.0.0")
                Path("changelog.d/new.md").write_text("### Breaking\n- New.\n")
                Path("changelog.d/README.md").write_text("- Form.\n")
                Path("changelog.d/old.md").write_text("### Breaking\n- Old, edited.\n")
                git("add", ".")
                git("commit", "-q", "-m", "two")
                git("tag", "v1.1.0")
                self.assertEqual(notes.added_fragments("v1.0.0", "v1.1.0"), ["### Breaking\n- New.\n"])
            finally:
                os.chdir(cwd)


class BreakingNotes(unittest.TestCase):
    def test_reads_lines_up_to_the_next_heading_without_comments(self) -> None:
        body = (
            "## Summary\r\n\r\nText.\r\n\r\n## Breaking change\r\n\r\n"
            "<!-- One line for users. -->\r\n- `--allow-empty` is removed.\r\n"
            "* Rename `--x` to `--y`.\r\n\r\n## Checklist\r\n- [x] Signed off\r\n"
        )
        self.assertEqual(
            notes.breaking_notes(body),
            ["`--allow-empty` is removed.", "Rename `--x` to `--y`."],
        )

    def test_none_and_placeholder_only_give_no_notes(self) -> None:
        self.assertEqual(notes.breaking_notes("## Breaking change\n\nNone.\n- n/a\n-\n"), [])
        self.assertEqual(
            notes.breaking_notes("## Breaking change\n<!--\n## Breaking change\nx\n-->\n"), []
        )

    def test_a_line_that_opens_with_a_placeholder_sentence_gives_no_note(self) -> None:
        body = (
            "## Breaking change\n\nNone. Faces now report area.\n- N/A. Nothing.\n"
            "- No change under default flags: `A::b` is removed.\n- Library: `C` is renamed.\n"
        )
        self.assertEqual(
            notes.breaking_notes(body),
            ["No change under default flags: `A::b` is removed.", "Library: `C` is renamed."],
        )

    def test_body_without_the_section_gives_no_notes(self) -> None:
        self.assertEqual(notes.breaking_notes("## Summary\n\nBreaking change: no heading.\n"), [])

    def test_old_release_note_heading_gives_no_notes(self) -> None:
        self.assertEqual(notes.breaking_notes("## Release note\n- Faster joints.\n"), [])


class Areas(unittest.TestCase):
    def test_every_named_area_without_the_scope(self) -> None:
        self.assertEqual(
            notes.areas_of("freecad, step: apply placements once (#437)"),
            (["FreeCAD", "STEP"], "apply placements once (#437)"),
        )

    def test_aliases_of_one_area_list_it_once(self) -> None:
        self.assertEqual(notes.areas_of("f3d, f3z: x"), (["Fusion"], "x"))

    def test_unscoped_or_unknown_scope_is_general_and_verbatim(self) -> None:
        for subject in ("Recover usable geometry (#476)", "widget: x", "(fix): inventor: x"):
            self.assertEqual(notes.areas_of(subject), ([notes.GENERAL], subject))

    def test_line_replaces_only_the_merged_pull_request_suffix(self) -> None:
        change = notes.Change(SHA, "", number=521)
        self.assertEqual(
            notes.change_line(change, "give edges a tolerance (#501) (#521)"),
            "Give edges a tolerance (#501) (#521)",
        )

    def test_line_without_a_pull_request_names_the_commit(self) -> None:
        self.assertEqual(notes.change_line(notes.Change(SHA, ""), "x"), f"X ({'a' * notes.SHORT_SHA})")


class Compatibility(unittest.TestCase):
    def test_ir_change_names_both_versions(self) -> None:
        line = notes.ir_change(
            'pub const IR_VERSION: &str = "8";', 'pub const IR_VERSION: &str = "9";'
        )
        self.assertIn("use IR 9", line)
        self.assertIn("does not read IR 8 files: decode the source files again", line)

    def test_unchanged_or_unknown_ir_gives_no_line(self) -> None:
        same = 'pub const IR_VERSION: &str = "9";'
        self.assertIsNone(notes.ir_change(same, same))
        self.assertIsNone(notes.ir_change(None, same))
        self.assertIsNone(notes.ir_change("", same))

    def test_support_changes_list_raised_new_and_removed_levels(self) -> None:
        old = "[format.step]\nlevel = 7\n[format.iges]\nlevel = 9\n[format.sat]\nlevel = 3\n"
        new = "[format.step]\nlevel = 8\n[format.iges]\nlevel = 9\n[format.nx]\nlevel = 1\n"
        self.assertEqual(
            notes.support_changes(old, new),
            ["`nx`: L1 (new)", "`sat`: no longer scored (was L3)", "`step`: L7 → L8"],
        )

    def test_missing_support_file_gives_no_changes(self) -> None:
        self.assertEqual(notes.support_changes(None, "[format.step]\nlevel = 8\n"), [])


class Render(unittest.TestCase):
    def render(
        self,
        changes: list,
        dependency_updates: int = 0,
        ir_line=None,
        support=(),
        curated_breaking=None,
        highlights=None,
    ) -> str:
        return notes.render(
            "v1.1.0",
            "v1.0.0",
            "o/r",
            changes,
            dependency_updates,
            ir_line,
            list(support),
            curated_breaking,
            highlights,
        )

    def breaking_changes(self, count: int, width: int = 0) -> list:
        padding = "x" * width
        return [
            notes.Change(
                f"{i:040x}",
                f"f3d: change {i}",
                number=i + 1,
                body=f"## Breaking change\n- Note {i}: {padding}\n",
            )
            for i in range(count)
        ]

    def test_routes_notes_and_orders_sections(self) -> None:
        changes = [
            notes.Change(
                "1" * 40,
                "f3d: a",
                number=1,
                login="zed",
                body="## Breaking change\n- Breaking: drop `--x`.\n- Remove `--y`.\n",
            ),
            notes.Change("2" * 40, "inventor: b", number=2, login="amy"),
            notes.Change("3" * 40, "inventor: c", number=3, login="Bob"),
            notes.Change("4" * 40, "ci: d", number=4, login="amy"),
            notes.Change("5" * 40, "e", number=5),
        ]
        text = self.render(changes, dependency_updates=2, ir_line="IR line.", support=["`step`: L7 → L8"])
        order = [
            "## Compatibility\n\n- IR line.\n- drop `--x`. (#1)\n- Remove `--y`. (#1)",
            "## Support levels\n\n- `step`: L7 → L8",
            "<b>Inventor</b> (2)",
            "<b>Fusion</b> (1)",
            "<b>General</b> (1)",
            "<b>Project</b> (2)",
            "- 2 dependency updates",
            "## Contributors\n\n@amy @Bob @zed",
            "[All changes since v1.0.0](https://github.com/o/r/compare/v1.0.0...v1.1.0)",
        ]
        positions = [text.index(part) for part in order]
        self.assertEqual(positions, sorted(positions))
        self.assertNotIn("Highlights", text)

    def test_curated_breaking_follows_the_ir_line_and_collapses_pr_notes(self) -> None:
        text = notes.render(
            "v1.1.0",
            "v1.0.0",
            "o/r",
            [notes.Change("1" * 40, "f3d: a", number=1, body="## Breaking change\n- PR note.\n")],
            0,
            "IR line.",
            ["`step`: L7 → L8"],
            ["Fragment note."],
        )
        order = [
            "## Compatibility\n\n- IR line.\n- Fragment note.\n\n<details>",
            "<b>Breaking changes by pull request</b> (1)</summary>\n\n- PR note. (#1)\n\n</details>",
            "## Support levels",
            "## Changes",
        ]
        positions = [text.index(part) for part in order]
        self.assertEqual(positions, sorted(positions))
        self.assertNotIn("## Breaking", text)

    def test_oversized_changes_keep_all_compatibility_notes(self) -> None:
        changes = [notes.Change("1" * 40, "f3d: " + "x" * 130_000, number=1,
                                body="## Breaking change\n- PR note.\n")]
        text = notes.render("v1.1.0", "v1.0.0", "o/r", changes, 0,
                            "IR line.", [], ["See the list below."])
        self.assertLessEqual(len(text), notes.RELEASE_BODY_LIMIT)
        self.assertIn("See the list below.", text)
        self.assertIn("PR note. (#1)", text)
        self.assertNotIn("<b>Fusion</b>", text)
        self.assertIn("[All changes since v1.0.0](https://github.com/o/r/compare/v1.0.0...v1.1.0)", text)

    def test_oversized_breaking_list_keeps_prefix_and_compare_link(self) -> None:
        changes = [notes.Change("1" * 40, "f3d: a", number=1,
                                body="## Breaking change\n" + "".join(
                                    f"- Note {i}: {'x' * 1000}\n" for i in range(200)
                                ))]
        text = notes.render("v1.1.0", "v1.0.0", "o/r", changes, 0,
                            "IR line.", [], ["See the list below."])
        self.assertLessEqual(len(text), notes.RELEASE_BODY_LIMIT)
        self.assertIn("See the list below.", text)
        self.assertIn("Note 0:", text)
        self.assertNotIn("Note 199:", text)
        self.assertIn("[More breaking changes](https://github.com/o/r/compare/v1.0.0...v1.1.0)", text)
        self.assertIn("</details>", text)

    def test_fixed_sections_alone_cannot_exceed_the_limit(self) -> None:
        text = notes.render("v1.1.0", "v1.0.0", "o/r", [], 0,
                            "x" * 130_000, [])
        self.assertLessEqual(len(text), notes.RELEASE_BODY_LIMIT)
        self.assertIn("[All changes since v1.0.0]", text)

    def test_empty_release_has_only_the_footer(self) -> None:
        text = self.render([])
        self.assertTrue(text.startswith("[Install instructions](https://github.com/o/r#install)"))
        self.assertNotIn("##", text)

    def test_one_dependency_update_is_singular(self) -> None:
        self.assertIn("- 1 dependency update\n", self.render([], dependency_updates=1))

    def test_highlights_render_first_and_skip_blank_blocks(self) -> None:
        changes = [
            notes.Change(
                "1" * 40,
                "f3d: a",
                number=1,
                login="amy",
                body="## Breaking change\n- Drop `--x`.\n",
            )
        ]
        text = self.render(
            changes,
            ir_line="IR line.",
            support=["`step`: L7 → L8"],
            highlights=["First highlight.", "   \n", "Second highlight."],
        )
        order = [
            "## Highlights\n\nFirst highlight.\n\nSecond highlight.",
            "## Compatibility",
            "## Support levels",
            "## Changes",
            "## Contributors",
            "[All changes since v1.0.0]",
        ]
        positions = [text.index(part) for part in order]
        self.assertEqual(positions, sorted(positions))
        self.assertTrue(text.startswith("## Highlights\n\n"))

    def test_blank_highlights_omit_section(self) -> None:
        text = self.render([], highlights=["", "  \n\t  "])
        self.assertNotIn("## Highlights", text)

    def test_breaking_at_inline_limit_stays_inline(self) -> None:
        changes = self.breaking_changes(notes.INLINE_BREAKING_LIMIT)
        for ir_line in (None, "IR line."):
            with self.subTest(ir_line=ir_line):
                text = self.render(changes, ir_line=ir_line)
                compatibility = text.split("## Changes", 1)[0]
                self.assertNotIn("<details>", compatibility)
                self.assertNotIn("Breaking changes by pull request", compatibility)
                self.assertIn("- Note 0: (#1)", compatibility)
                self.assertIn(
                    f"- Note {notes.INLINE_BREAKING_LIMIT - 1}: (#{notes.INLINE_BREAKING_LIMIT})",
                    compatibility,
                )
                if ir_line:
                    self.assertIn("## Compatibility\n\n- IR line.\n- Note 0:", compatibility)

    def test_breaking_above_inline_limit_collapses_without_curated_notes(self) -> None:
        count = notes.INLINE_BREAKING_LIMIT + 1
        changes = self.breaking_changes(count)
        text = self.render(changes)
        self.assertIn(
            f"## Compatibility\n\n<details><summary><b>Breaking changes by pull request</b> ({count})</summary>\n\n- Note 0:",
            text,
        )
        self.assertNotIn("## Compatibility\n\n- ", text)
        self.assertEqual(text.count("<details>"), text.count("</details>"))

    def test_breaking_above_inline_limit_keeps_ir_line_above_details(self) -> None:
        count = notes.INLINE_BREAKING_LIMIT + 1
        changes = self.breaking_changes(count)
        text = self.render(changes, ir_line="IR line.")
        self.assertIn(
            f"## Compatibility\n\n- IR line.\n\n<details><summary><b>Breaking changes by pull request</b> ({count})</summary>",
            text,
        )
        self.assertEqual(text.count("<details>"), text.count("</details>"))

    def test_curated_breaking_without_ir_line_collapses_single_pr_note(self) -> None:
        text = self.render(
            self.breaking_changes(1),
            curated_breaking=["Curated note."],
        )
        self.assertIn(
            "## Compatibility\n\n- Curated note.\n\n<details><summary><b>Breaking changes by pull request</b> (1)</summary>",
            text,
        )
        self.assertEqual(text.count("<details>"), text.count("</details>"))

    def test_oversized_auto_collapsed_breaking_list_keeps_valid_details(self) -> None:
        text = self.render(self.breaking_changes(200, width=1000))
        self.assertLessEqual(len(text), notes.RELEASE_BODY_LIMIT)
        self.assertIn("## Compatibility\n\n<details><summary><b>Breaking changes by pull request</b> (200)</summary>", text)
        self.assertIn("Note 0:", text)
        self.assertNotIn("Note 199:", text)
        self.assertIn("[More breaking changes](https://github.com/o/r/compare/v1.0.0...v1.1.0)", text)
        self.assertEqual(text.count("<details>"), text.count("</details>"))

    def test_oversized_inline_breaking_list_stays_inline(self) -> None:
        text = self.render(self.breaking_changes(notes.INLINE_BREAKING_LIMIT, width=20_000))
        self.assertLessEqual(len(text), notes.RELEASE_BODY_LIMIT)
        compatibility = text.split("## Changes", 1)[0]
        self.assertNotIn("<details>", compatibility)
        self.assertIn("Note 0:", compatibility)
        self.assertIn("[More breaking changes](https://github.com/o/r/compare/v1.0.0...v1.1.0)", compatibility)

    def test_oversized_highlights_retain_compare_link_and_valid_details(self) -> None:
        text = self.render(
            self.breaking_changes(12),
            highlights=["h" * 130_000],
        )
        self.assertLessEqual(len(text), notes.RELEASE_BODY_LIMIT)
        self.assertTrue(text.startswith("## Highlights\n\n"))
        self.assertIn("[All changes since v1.0.0](https://github.com/o/r/compare/v1.0.0...v1.1.0)", text)
        self.assertEqual(text.count("<details>"), text.count("</details>"))

    def test_near_limit_highlights_drop_collapsed_pr_list_cleanly(self) -> None:
        changes = self.breaking_changes(15)
        compare = "https://github.com/o/r/compare/v1.0.0...v1.1.0"
        header = "## Highlights\n\n"
        fixed_tail = (
            f"\n\n## Changes\n\nThe list is too long for this page: [all changes since v1.0.0]({compare})."
            f"\n\n[Install instructions](https://github.com/o/r#install) · [All changes since v1.0.0]({compare})\n"
        )
        # Leave room for fixed sections, but less than the empty collapsed <details> block.
        highlight = "h" * (notes.RELEASE_BODY_LIMIT - len(header) - len(fixed_tail) - 20)
        text = self.render(changes, highlights=[highlight])
        self.assertLessEqual(len(text), notes.RELEASE_BODY_LIMIT)
        self.assertIn("[All changes since v1.0.0]", text)
        self.assertNotIn("<details>", text)
        self.assertEqual(text.count("<details>"), text.count("</details>"))

    def test_oversized_highlights_with_code_fence_stays_balanced(self) -> None:
        highlight = "```rust\n" + ("let x = 1;\n" * 12_000) + "```"
        text = self.render([], highlights=[highlight])
        self.assertLessEqual(len(text), notes.RELEASE_BODY_LIMIT)
        self.assertIn("[All changes since v1.0.0]", text)
        self.assertIsNone(notes.open_fence(text))

    def test_truncation_closes_four_char_fences_at_boundary_offsets(self) -> None:
        compare = "https://github.com/o/r/compare/v1.0.0...v1.1.0"
        footer = f"\n\n[All changes since v1.0.0]({compare})\n"
        limit = notes.RELEASE_BODY_LIMIT - len(footer)
        header_len = len("## Highlights\n\n")
        for fence_open, fence_close in (("~~~~rust", "~~~~"), ("````rust", "````")):
            for offset in range(-12, 10):
                pad = limit - header_len + offset
                highlight = "a" * pad + f"\n{fence_open}\nlet x = 1;\n{fence_close}"
                with self.subTest(fence=fence_open, offset=offset):
                    text = self.render([], highlights=[highlight])
                    self.assertLessEqual(len(text), notes.RELEASE_BODY_LIMIT)
                    self.assertIsNone(notes.open_fence(text))
                    link_pos = text.rindex(f"[All changes since v1.0.0]({compare})")
                    last_fence = text.rfind(fence_close)
                    if fence_open[:4] in text:
                        self.assertGreater(link_pos, last_fence)

    def test_truncation_closes_authored_details_summary_and_nested_blocks(self) -> None:
        compare = "https://github.com/o/r/compare/v1.0.0...v1.1.0"
        footer = f"\n\n[All changes since v1.0.0]({compare})\n"
        limit = notes.RELEASE_BODY_LIMIT - len(footer)
        header_len = len("## Highlights\n\n")
        cases = (
            ("single", "<details><summary>More</summary>\n\n", "x" * 130_000 + "\n\n</details>"),
            (
                "nested",
                "<details><summary>Outer</summary>\n\n<details><summary>Inner</summary>\n\n",
                "x" * 130_000 + "\n\n</details>\n\n</details>",
            ),
            (
                "fence_in_details",
                "<details><summary>Code</summary>\n\n~~~~rust\n",
                "let x = 1;\n" * 12_000 + "~~~~\n\n</details>",
            ),
        )
        for name, opening, tail in cases:
            with self.subTest(case=name):
                text = self.render([], highlights=[opening + tail])
                self.assertLessEqual(len(text), notes.RELEASE_BODY_LIMIT)
                scanned, fence, in_comment = notes.scan_markdown(text)
                self.assertIsNone(fence)
                self.assertFalse(in_comment)
                self.assertEqual(notes.details_state(scanned), (0, False))
                link_pos = text.rindex(f"[All changes since v1.0.0]({compare})")
                self.assertGreater(link_pos, text.rfind("</details>"))

        for offset in range(-20, 20):
            pad = limit - header_len + offset
            highlight = "a" * pad + "\n<details><summary>Title</summary>\nbody\n</details>"
            with self.subTest(boundary_offset=offset):
                text = self.render([], highlights=[highlight])
                self.assertLessEqual(len(text), notes.RELEASE_BODY_LIMIT)
                scanned, fence, in_comment = notes.scan_markdown(text)
                self.assertIsNone(fence)
                self.assertFalse(in_comment)
                self.assertEqual(notes.details_state(scanned), (0, False))
                link_pos = text.rindex(f"[All changes since v1.0.0]({compare})")
                self.assertGreater(link_pos, text.rfind("</details>"))


if __name__ == "__main__":
    unittest.main()
