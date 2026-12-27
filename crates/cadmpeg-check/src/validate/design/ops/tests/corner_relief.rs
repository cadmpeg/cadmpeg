// SPDX-License-Identifier: Apache-2.0
//! A corner relief's corners are pairs of distinct single edges (§6.6).

use super::*;
use cadmpeg_ir::design::ops::sheet_metal::{CornerRelief, CornerReliefCentre};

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
fn a_corner_relief_names_at_least_one_corner() {
    assert_finding(
        &corner_relief(Vec::new()),
        "design.cornerrelief-corners-empty",
    );
}

#[test]
fn each_corner_relief_selection_picks_one_edge() {
    let face = named(vec![entity(NameKind::Face, 1)]);
    let two = named(vec![entity(NameKind::Edge, 2), entity(NameKind::Edge, 3)]);
    for second in [face, two] {
        assert_finding(
            &corner_relief(vec![[edge(1), second]]),
            "design.picks-other-one",
        );
    }
}

#[test]
fn a_corner_relief_corner_joins_two_edges() {
    assert_finding(
        &corner_relief(vec![[edge(1), edge(1)]]),
        "design.cornerrelief-corner-two-selections-one",
    );
}
