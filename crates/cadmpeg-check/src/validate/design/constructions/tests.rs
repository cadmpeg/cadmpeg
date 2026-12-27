// SPDX-License-Identifier: Apache-2.0

use std::collections::BTreeMap;

use crate::validate::design::fixture::design_findings;
use cadmpeg_core::decode::DecodePolicy;
use cadmpeg_ir::design::construction::{
    kinds, Construction, ConstructionInput, FrameAxis, FrameValue, InputReference, InputRole,
    PostStep, Relation, Subject,
};
use cadmpeg_ir::design::container::Container;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::datum::{Datum, DatumElement};
use cadmpeg_ir::design::selection::{
    Anchor, Members, PickTarget, Picked, Picks, PrincipalEntity, Selection,
};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::normalize::normalize;
use cadmpeg_ir::scalar::Length;
use cadmpeg_ir::test_support::design::document;
use cadmpeg_ir::units::FinitePoint3;
use cadmpeg_ir::units::UnitVector3;

const IDENTITY: &str = "design.placement-no-inputs-no-bound-step";

fn placed_at(z: f64) -> CadIr {
    let mut ir = document();
    let Container::Ordered { placement, .. } = &mut ir.design.containers[0] else {
        panic!("{:?}", ir.design.containers);
    };
    let axis = |x: f64, y: f64, z: f64| UnitVector3::new(Vector3::new(x, y, z)).unwrap();
    *placement = Some(Box::new(Construction::<kinds::Frame> {
        inputs: Vec::new(),
        after: Vec::new(),
        solution: None,
        mode: None,
        resolved: Some(FrameValue {
            origin: FinitePoint3::new(Point3::new(0.0, 0.0, z)).unwrap(),
            x_axis: axis(1.0, 0.0, 0.0),
            y_axis: axis(0.0, 1.0, 0.0),
            z_axis: axis(0.0, 0.0, 1.0),
        }),
        resolved_in: BTreeMap::new(),
    }));
    ir
}

fn identity_findings(ir: &CadIr) -> Vec<String> {
    design_findings(ir)
        .into_iter()
        .filter(|finding| finding.rule.as_str() == IDENTITY)
        .filter_map(|finding| finding.entity)
        .collect()
}

#[test]
fn an_ordered_container_placement_at_the_identity_is_absent() {
    assert_eq!(
        identity_findings(&placed_at(0.0)),
        ["test:design:container#timeline"]
    );
    assert!(identity_findings(&placed_at(5.0)).is_empty());
}

const LEADING_OFFSET: &str = "design.plane-frame-coincident-one-planar-reference";

fn coincident(entity: PrincipalEntity) -> ConstructionInput {
    ConstructionInput {
        role: Some(InputRole {
            subject: Subject::Whole,
            relation: Relation::Coincident,
        }),
        reference: Some(InputReference::Picks(Selection {
            at: Anchor::Input,
            picks: Picks::Named(
                Members::new(vec![Picked::new(PickTarget::Principal {
                    entity,
                    container: None,
                })])
                .unwrap(),
            ),
            native: None,
        })),
        value: None,
        reversed: None,
    }
}

fn raised_plane(inputs: Vec<ConstructionInput>) -> CadIr {
    let mut ir = document();
    ir.design.features[0].definition.operation = FeatureOperation::Datum(Box::new(Datum {
        element: DatumElement::Plane(Construction::<kinds::Plane> {
            inputs,
            after: vec![PostStep::Translate {
                axis: FrameAxis::Z,
                distance: Dimension::Literal(Length::new(10.0).unwrap()),
            }],
            solution: None,
            mode: None,
            resolved: None,
            resolved_in: BTreeMap::new(),
        }),
        link: None,
        native_options: BTreeMap::new(),
        source_settings: BTreeMap::new(),
    }));
    ir
}

fn has_leading_offset(ir: &CadIr) -> bool {
    design_findings(ir)
        .iter()
        .any(|finding| finding.rule.as_str() == LEADING_OFFSET)
}

#[test]
fn normalizing_leaves_no_plane_whose_leading_z_step_is_an_offset_input() {
    let mut one = raised_plane(vec![coincident(PrincipalEntity::XyPlane)]);
    assert!(has_leading_offset(&one));
    normalize(&mut one, &DecodePolicy::default()).unwrap();
    assert!(!has_leading_offset(&one));

    let mut two = raised_plane(vec![
        coincident(PrincipalEntity::XyPlane),
        coincident(PrincipalEntity::Origin),
    ]);
    normalize(&mut two, &DecodePolicy::default()).unwrap();
    assert!(!has_leading_offset(&two));
}
