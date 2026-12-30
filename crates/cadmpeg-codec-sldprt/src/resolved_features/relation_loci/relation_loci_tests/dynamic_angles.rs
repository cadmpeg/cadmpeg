// SPDX-License-Identifier: Apache-2.0

use super::{dimension_parameter, dynamic_relation, unmarked_definition};
use crate::classification::FeatureInputRelationFamily;
use crate::design_read::parameters::ParameterValue;
use crate::design_read::relations::SketchConstraintDefinitionInput;
use crate::test_support::design::line_entity;
use cadmpeg_ir::design::ids::SketchId;
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::scalar::Angle;

#[test]
fn dynamic_angle_prefers_an_explicit_line_over_a_conflicting_solver_alias() {
    let sketch = SketchId::mint("synthetic:test:id#sketch").unwrap();
    let mut explicit = line_entity(
        "synthetic:test:id#explicit-line",
        &sketch,
        Point2::new(0.0, 0.0),
        Point2::new(1.0, 0.0),
    );
    explicit.native_ref = Some("line-marker".into());
    let mut conflicting = line_entity(
        "synthetic:test:id#conflicting-solver-line",
        &sketch,
        Point2::new(0.0, 0.0),
        Point2::new(0.0, 1.0),
    );
    conflicting.geometry_ref = Some("feature:solver-line:0".into());
    let mut second = line_entity(
        "synthetic:test:id#second-line",
        &sketch,
        Point2::new(0.0, 0.0),
        Point2::new(0.866_025_403_784_438_6, 0.5),
    );
    second.geometry_ref = Some("feature:solver-line:1".into());
    let mut relation = dynamic_relation(FeatureInputRelationFamily::Angle, [0, 1]);
    relation.operands[0].entity_ref = Some("line-marker".into());
    let parameter = dimension_parameter(
        "30deg",
        ParameterValue::Angle(Angle::new(std::f64::consts::PI / 6.0).unwrap()),
    );

    assert!(matches!(
        unmarked_definition(
            &relation,
            &parameter,
            &sketch,
            &[explicit, conflicting, second]
        ),
        Some(SketchConstraintDefinitionInput::Angle { .. })
    ));
}

#[test]
fn a_named_line_finds_its_partner_at_the_supplement_of_the_stated_angle() {
    let sketch = SketchId::mint("synthetic:test:id#sketch").unwrap();
    let mut named = line_entity(
        "synthetic:test:id#named-line",
        &sketch,
        Point2::new(0.0, 0.0),
        Point2::new(1.0, 0.0),
    );
    named.native_ref = Some("line-marker".into());
    let partner = line_entity(
        "synthetic:test:id#partner",
        &sketch,
        Point2::new(0.0, 0.0),
        Point2::new(0.866_025_403_784_438_6, 0.5),
    );
    let mut relation = dynamic_relation(FeatureInputRelationFamily::Angle, [0, 1]);
    relation.operands[0].entity_ref = Some("line-marker".into());
    let parameter = dimension_parameter(
        "150deg",
        ParameterValue::Angle(Angle::new(150.0_f64.to_radians()).unwrap()),
    );

    assert_eq!(
        unmarked_definition(
            &relation,
            &parameter,
            &sketch,
            &[named.clone(), partner.clone()]
        ),
        Some(SketchConstraintDefinitionInput::Angle {
            first: named.id().clone(),
            second: partner.id().clone(),
            parameter: parameter.id.clone(),
        })
    );
}
