// SPDX-License-Identifier: Apache-2.0
//! A corner relief's corners are pairs of distinct single edges (§6.6).

use super::*;
use crate::design::ops::sheet_metal::{CornerRelief, CornerReliefCentre};

fn edge(index: u32) -> SetSelection {
    named(vec![entity(NameKind::Edge, index)])
}

fn corner_relief(corners: Vec<[SetSelection; 2]>) -> CadIr {
    with(sheet(SheetMetalKind::CornerRelief {
        corners,
        relief: CornerRelief::Square {
            width: Some(Dimension::Literal(positive(2.0))),
        },
        centre: CornerReliefCentre::BendCentreLines,
    }))
}

#[test]
fn a_corner_relief_of_edge_pairs_breaks_no_rule() {
    assert_no_design_finding(&corner_relief(vec![[edge(1), edge(2)], [edge(3), edge(4)]]));
}

#[test]
fn a_corner_relief_with_unread_picks_is_not_checked() {
    assert_no_design_finding(&corner_relief(vec![[unread(), unread()]]));
}

#[test]
fn a_corner_relief_names_at_least_one_corner() {
    assert_finding(&corner_relief(Vec::new()), "CornerRelief.corners is empty");
}

#[test]
fn each_corner_relief_selection_picks_one_edge() {
    let face = named(vec![entity(NameKind::Face, 1)]);
    let two = named(vec![entity(NameKind::Edge, 2), entity(NameKind::Edge, 3)]);
    for second in [face, two] {
        assert_finding(
            &corner_relief(vec![[edge(1), second]]),
            "CornerRelief.corners picks other than one edge",
        );
    }
}

#[test]
fn a_corner_relief_corner_joins_two_edges() {
    assert_finding(
        &corner_relief(vec![[edge(1), edge(1)]]),
        "a CornerRelief corner's two selections are one",
    );
}
