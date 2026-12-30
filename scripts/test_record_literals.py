#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Unit tests for ``record_literals.py``."""

import unittest

import record_literals

EDGE = record_literals.Record(
    "Edge", ("id", "carrier"), frozenset({"name", "uses"}),
    frozenset({"id", "carrier", "name", "uses"}),
)
KNOWN = {"Edge": [EDGE]}


def fixed(source):
    return record_literals.fix(source, KNOWN)[0]


class RecordLiterals(unittest.TestCase):
    def test_a_stated_optional_field_stays_in_the_literal(self) -> None:
        self.assertEqual(
            fixed("let e = Edge { id, carrier: c(1, 2), name: Some(n), uses: Vec::new() };"),
            "let e = Edge { name: Some(n), ..Edge::new(id, c(1, 2)) };",
        )

    def test_a_record_that_states_no_optional_field_is_its_constructor(self) -> None:
        self.assertEqual(
            fixed("f(ir::Edge { carrier: b, id: a, uses: vec![], name: None })"),
            "f(ir::Edge::new(a, b))",
        )

    def test_a_value_is_cloned_before_it_is_moved(self) -> None:
        self.assertEqual(
            fixed("Edge { id: key.clone(), carrier: b, name: Some(n), uses: key }"),
            "Edge { name: Some(n), uses: key.clone(), ..Edge::new(key, b) }",
        )
        self.assertEqual(
            fixed("Edge { carrier: id.clone(), id, name: None, uses: vec![] }"),
            "Edge::new(id.clone(), id)",
        )

    def test_nested_literals_are_rewritten_from_the_inside(self) -> None:
        inner = "Edge { id: 1, carrier: 2, name: None, uses: Vec::new() }"
        self.assertEqual(
            fixed(f"Edge {{ id: 0, carrier: {inner}, name: None, uses: vec![{inner}] }}"),
            "Edge { uses: vec![Edge::new(1, 2)], ..Edge::new(0, Edge::new(1, 2)) }",
        )

    def test_a_comma_inside_type_arguments_does_not_end_a_field(self) -> None:
        self.assertEqual(
            fixed("Edge { id: g::<A, B>(x), carrier, name: None, uses: Vec::new() }"),
            "Edge::new(g::<A, B>(x), carrier)",
        )

    def test_a_value_that_is_matched_is_still_a_literal(self) -> None:
        self.assertEqual(
            fixed("matches!(Edge { id, carrier, name: None, uses: vec![] }, Edge { .. })"),
            "matches!(Edge::new(id, carrier), Edge { .. })",
        )
        self.assertEqual(
            fixed("let e: Edge = f(Edge { id, carrier, name: None, uses: vec![] });"),
            "let e: Edge = f(Edge::new(id, carrier));",
        )

    def test_other_uses_of_the_name_stay(self) -> None:
        for source in (
            "let Edge { id, carrier, name, uses } = edge;",
            "match e { Edge { id, carrier, name, uses } => id }",
            "Some(Edge { id, carrier, name, uses }) = held",
            "let K { a: Some(Edge { id, carrier, name: None, uses }), } = &held else { return };",
            "matches!(held, None | Some(Edge { id: 1, carrier, name: None, uses }) if id)",
            "match e { K { a: Edge { id, carrier, name, uses } } => id }",
            "match e { K { a: Some(Edge { id, carrier, name, uses }), .. } if id => id }",
            "uses.map(|Edge { id, carrier, name, uses }| id)",
            "Edge { id, ..edge }",
            "Edge { name: None, ..Edge::new(id, carrier) }",
            "struct Edge { id: A, carrier: B, name: C, uses: D }",
            "impl Edge { }",
            "// Edge { id, carrier, name, uses }",
            '"Edge { id, carrier, name, uses }"',
        ):
            with self.subTest(source):
                self.assertEqual(fixed(source), source)

    def test_a_comment_that_would_be_lost_leaves_the_literal(self) -> None:
        source = "Edge {\n    // Why.\n    id,\n    carrier,\n    name: None,\n    uses: vec![],\n}"
        new, left = record_literals.fix(source, KNOWN)
        self.assertEqual(new, source)
        self.assertEqual(len(left), 1)

    def test_the_repository_declares_records(self) -> None:
        records = record_literals.records()
        self.assertEqual(records["Edge"][0].arguments[0], "id")
        self.assertIn("name", records["Body"][0].optional)
        self.assertEqual(records["Occurrence"][0].arguments, ("id", "prototype", "transform"))


if __name__ == "__main__":
    unittest.main()
