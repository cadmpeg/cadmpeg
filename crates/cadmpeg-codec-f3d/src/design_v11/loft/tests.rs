// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::swept::{Loft, SectionForm, Spine};
use cadmpeg_ir::design::options::{Boolean, BooleanOp, Targets};

use crate::design_v11::body::tests::{group, names, reference, scope, Document, Stated};
use crate::loss::F3dLossCode;
use crate::records::feature::extrude::DesignExtrudeOperation;
use crate::records::feature::path_features::DesignLoftConstruction;
use crate::records::feature::scope::{DesignFeatureKind, DesignScopePayloadMut};
use crate::records::topology::construction::DesignConstructionOperandGroup;
use crate::records::topology::extrude_selection::DesignOperandRole;

const PROFILE: DesignOperandRole = DesignOperandRole::PROFILE;
const POINT: DesignOperandRole = DesignOperandRole::ROLE_0X21;
const RAIL: DesignOperandRole = DesignOperandRole::ROLE_0X7;
const BODIES: DesignOperandRole = DesignOperandRole::BODIES_B;

/// A join whose sections and rails are the groups after `records` and at
/// `rails`.
fn lofted(
    records: &[u32],
    rails: &[u32],
    groups: impl IntoIterator<Item = DesignConstructionOperandGroup>,
) -> Stated {
    let mut scope = scope(DesignFeatureKind::Loft);
    if let DesignScopePayloadMut::Loft(slot) = scope.payload_mut() {
        *slot = Some(DesignLoftConstruction {
            operation: DesignExtrudeOperation::Join,
            operation_offset: 0,
            reference_target: None,
            section_records: records.to_vec(),
            rail_groups: rails.to_vec(),
            closed_flag: None,
            solid_flag: None,
        });
    }
    Document::new([scope]).groups(groups).stated()
}

fn loft(stated: &Stated) -> &Loft {
    let FeatureOperation::Loft(loft) = &stated.operation else {
        panic!("expected a loft")
    };
    loft
}

fn sections(stated: &Stated) -> Vec<Vec<i64>> {
    loft(stated)
        .sections
        .iter()
        .map(|section| {
            let SectionForm::Profile(profile) = &section.form else {
                panic!("expected a profile")
            };
            names(profile)
        })
        .collect()
}

#[test]
fn a_loft_states_its_sections_its_rails_and_its_bodies() {
    let stated = lofted(
        &[109, 99],
        &[120, 130],
        [
            group(0, 100, &[101], PROFILE),
            group(2, 110, &[111, 112], PROFILE),
            group(5, 120, &[121], RAIL),
            group(7, 130, &[131], RAIL),
            group(9, 140, &[141], BODIES),
        ],
    );
    assert!(stated.noted(F3dLossCode::FeatureSweepResultModeInferred));
    assert!(stated.complete());
    assert_eq!(sections(&stated), [vec![111, 112], vec![101]]);
    let loft = loft(&stated);
    assert_eq!(
        loft.guides
            .iter()
            .map(|guide| names(&guide.path))
            .collect::<Vec<_>>(),
        [[121], [131]]
    );
    assert!(loft.start.is_none() && loft.end.is_none() && loft.spine.is_none());
    let Some(Boolean::Apply {
        op: BooleanOp::Join,
        targets: Some(Targets::Selected(targets)),
    }) = &loft.output.boolean
    else {
        panic!("expected a join")
    };
    assert_eq!(names(targets), [141]);
}

#[test]
fn point_sections_end_the_loft_and_one_rail_is_its_centerline() {
    let stated = lofted(
        &[99, 109, 119],
        &[130],
        [
            group(0, 100, &[101], POINT),
            group(2, 110, &[111], PROFILE),
            group(4, 120, &[121], POINT),
            group(6, 130, &[131], RAIL),
            group(8, 140, &[141], BODIES),
        ],
    );
    assert!(stated.noted(F3dLossCode::FeatureLoftCenterlineAssumed));
    assert!(stated.noted(F3dLossCode::FeatureSweepResultModeInferred));
    assert!(stated.complete());
    assert_eq!(sections(&stated), [[111]]);
    let loft = loft(&stated);
    for (end, record) in [(&loft.start, 101), (&loft.end, 121)] {
        let point = &end.as_ref().unwrap().point;
        assert_eq!(names(reference(&point.inputs[0])), [record]);
    }
    let Some(Spine::Centerline { path, .. }) = &loft.spine else {
        panic!("expected a centerline")
    };
    assert_eq!(names(path), [131]);
    assert!(loft.guides.is_empty());
}

#[test]
fn an_operand_of_a_loft_that_is_not_read_is_named() {
    let stated = lofted(
        &[99, 109],
        &[120],
        [
            group(0, 100, &[], PROFILE),
            group(2, 110, &[111], PROFILE),
            group(5, 120, &[121], RAIL),
            group(7, 140, &[141], BODIES),
        ],
    );
    assert!(!stated.marked);
    assert!(stated.lost("a section"));

    let stated = lofted(
        &[99, 109, 119],
        &[],
        [
            group(0, 100, &[101], PROFILE),
            group(2, 110, &[111], POINT),
            group(5, 120, &[121], PROFILE),
            group(7, 140, &[141], BODIES),
        ],
    );
    assert!(stated.marked);
    assert!(stated.lost("a point between two sections"));
    assert_eq!(sections(&stated), [[101], [121]]);
}

#[test]
fn a_loft_states_closed_and_its_body_form_from_its_stored_flags() {
    use crate::records::feature::path_features::DesignStoredFlag;
    use cadmpeg_ir::design::options::BodyForm;
    for (closed, solid, expected_closed, expected_body, inferred) in [
        (Some(1), Some(1), Some(true), Some(BodyForm::Solid), false),
        (Some(0), Some(1), Some(false), Some(BodyForm::Solid), false),
        (Some(2), Some(1), None, Some(BodyForm::Solid), false),
        (None, None, None, Some(BodyForm::Solid), true),
    ] {
        let mut scope = scope(DesignFeatureKind::Loft);
        if let DesignScopePayloadMut::Loft(slot) = scope.payload_mut() {
            *slot = Some(DesignLoftConstruction {
                operation: DesignExtrudeOperation::Join,
                operation_offset: 29,
                reference_target: None,
                section_records: vec![99, 109],
                rail_groups: Vec::new(),
                closed_flag: closed.map(|value| DesignStoredFlag { value, offset: 56 }),
                solid_flag: solid.map(|value| DesignStoredFlag { value, offset: 57 }),
            });
        }
        let stated = Document::new([scope])
            .groups([
                group(0, 100, &[101], PROFILE),
                group(2, 110, &[111], PROFILE),
                group(9, 140, &[141], BODIES),
            ])
            .stated();
        let loft = loft(&stated);
        assert_eq!(
            loft.shape.closed,
            expected_closed.map(cadmpeg_ir::design::dimension::Dimension::Literal),
            "{closed:?}"
        );
        assert_eq!(loft.output.body, expected_body, "{solid:?}");
        assert_eq!(
            stated.noted(F3dLossCode::FeatureSweepResultModeInferred),
            inferred,
            "{solid:?}"
        );
        assert_eq!(
            stated.lost("the closed setting"),
            closed == Some(2),
            "{closed:?}"
        );
    }
}
