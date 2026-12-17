// SPDX-License-Identifier: Apache-2.0
//! A corner seam's corners are pairs of distinct single edges, and the rule it
//! names is a rule of its scope (§6.6).

use super::*;
use crate::design::ops::shared::PairElement;
use crate::design::ops::sheet_metal::{CornerRelief, CornerSeamForm};
use crate::scalar::NonNegativeLength;
use crate::ReadOptions;

fn edge(index: u32) -> SetSelection {
    named(vec![entity(NameKind::Edge, index)])
}

fn corner_seam(corners: Vec<[SetSelection; 2]>, rule: Option<&str>) -> FeatureOperation {
    sheet(SheetMetalKind::CornerSeam {
        corners,
        seam: CornerSeamForm::Overlap {
            gap: Some(Dimension::Literal(NonNegativeLength::new(0.5).unwrap())),
            over: Some(PairElement::First),
        },
        relief: Some(CornerRelief::Round {
            diameter: Some(Dimension::Literal(positive(2.0))),
        }),
        rule: rule.map(|key| id("sheet-metal-rule", key)),
    })
}

#[test]
fn a_corner_seam_of_edge_pairs_breaks_no_rule_and_reads_back() {
    let mut ir = with(corner_seam(
        vec![[edge(1), edge(2)], [edge(3), edge(4)]],
        Some("gauge"),
    ));
    ir.design.sheet_metal_rules.push(rule("gauge", &[0.5, 1.0]));
    assert_no_design_finding(&ir);
    let bytes = cadmpeg_core::serde_erase::json::to_vec(&ir).unwrap();
    let (read, report, _) = CadIr::read(&bytes, &ReadOptions::default())
        .unwrap()
        .without_sidecar();
    assert!(report.is_empty(), "{report:#?}");
    assert_eq!(read.design.features, ir.design.features);
}

#[test]
fn a_corner_seam_with_unread_picks_is_not_checked() {
    assert_no_design_finding(&with(corner_seam(vec![[unread(), unread()]], None)));
}

#[test]
fn a_corner_seam_names_at_least_one_corner() {
    assert_finding(
        &with(corner_seam(Vec::new(), None)),
        "CornerSeam.corners is empty",
    );
}

#[test]
fn each_corner_seam_selection_picks_one_edge() {
    let face = named(vec![entity(NameKind::Face, 1)]);
    assert_finding(
        &with(corner_seam(vec![[edge(1), face]], None)),
        "CornerSeam.corners picks other than one edge",
    );
    let two = named(vec![entity(NameKind::Edge, 2), entity(NameKind::Edge, 3)]);
    assert_finding(
        &with(corner_seam(vec![[edge(1), two]], None)),
        "CornerSeam.corners picks other than one edge",
    );
}

#[test]
fn a_corner_seam_corner_joins_two_edges() {
    assert_finding(
        &with(corner_seam(vec![[edge(1), edge(1)]], None)),
        "a CornerSeam corner's two selections are one",
    );
}

#[test]
fn a_corner_seam_rule_is_a_rule_of_its_scope() {
    assert_finding(
        &with(corner_seam(vec![[edge(1), edge(2)]], Some("absent"))),
        "is no rule of the feature's scope",
    );
}
