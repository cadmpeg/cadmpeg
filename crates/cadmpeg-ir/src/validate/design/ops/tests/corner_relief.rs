// SPDX-License-Identifier: Apache-2.0
//! A corner relief's corners are pairs of distinct bends, each picked by one
//! face, and the rule it names is a rule of its scope (§6.6).

use super::*;
use crate::design::ops::sheet_metal::CornerCut;
use crate::ReadOptions;

fn face(index: u32) -> SetSelection {
    named(vec![entity(NameKind::Face, index)])
}

fn corner_relief(
    corners: Vec<[SetSelection; 2]>,
    cut: CornerCut,
    rule: Option<&str>,
) -> FeatureOperation {
    sheet(SheetMetalKind::CornerRelief {
        corners,
        cut,
        rule: rule.map(|key| id("sheet-metal-rule", key)),
    })
}

fn round() -> CornerCut {
    CornerCut::Round {
        radius: Some(Dimension::Literal(positive(4.0))),
    }
}

#[test]
fn a_corner_relief_of_bend_pairs_breaks_no_rule_and_reads_back() {
    for cut in [
        round(),
        CornerCut::Square {
            width: Some(Dimension::Literal(positive(3.0))),
        },
        CornerCut::Tear,
        CornerCut::Native(NonBlankString::new("test:cut").unwrap()),
    ] {
        let mut ir = with(corner_relief(
            vec![[face(1), face(2)], [face(3), face(4)]],
            cut,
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
}

#[test]
fn a_corner_relief_with_no_radius_is_marked_unstated() {
    let mut ir = with(corner_relief(
        vec![[face(1), face(2)]],
        CornerCut::Round { radius: None },
        None,
    ));
    assert_finding(&ir, "CornerCut::Round.radius is absent");
    ir.design.features[0].unstated = Some(crate::topology::Unstated::Members);
    assert_no_design_finding(&ir);
}

#[test]
fn a_corner_relief_with_unread_picks_is_not_checked() {
    assert_no_design_finding(&with(corner_relief(
        vec![[unread(), unread()]],
        round(),
        None,
    )));
}

#[test]
fn a_corner_relief_names_at_least_one_corner() {
    assert_finding(
        &with(corner_relief(Vec::new(), round(), None)),
        "CornerRelief.corners is empty",
    );
}

#[test]
fn each_corner_relief_selection_picks_one_face() {
    let edge = named(vec![entity(NameKind::Edge, 1)]);
    let two = named(vec![entity(NameKind::Face, 2), entity(NameKind::Face, 3)]);
    for other in [edge, two] {
        assert_finding(
            &with(corner_relief(vec![[face(1), other]], round(), None)),
            "CornerRelief.corners picks other than one cylindrical face",
        );
    }
}

#[test]
fn a_corner_relief_corner_joins_two_bends() {
    assert_finding(
        &with(corner_relief(vec![[face(1), face(1)]], round(), None)),
        "a CornerRelief corner's two selections are one",
    );
}

#[test]
fn a_corner_relief_rule_is_a_rule_of_its_scope() {
    assert_finding(
        &with(corner_relief(
            vec![[face(1), face(2)]],
            round(),
            Some("absent"),
        )),
        "is no rule of the feature's scope",
    );
}
