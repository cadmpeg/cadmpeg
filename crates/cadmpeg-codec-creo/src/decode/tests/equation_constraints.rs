// SPDX-License-Identifier: Apache-2.0
//! Unit tests for section-equation constraint transfer.

use super::{disabling_relations, equation_definition, indexed_segment};
use crate::decode::section::relation::{LocusPair, SectionRelationKind};
use crate::decode::sketch::axis::SectionAxis;
use crate::decode::sketch_transfer::constraints::{
    section_equation_axis_distance_constraints, section_equation_equal_distance_constraints,
    section_equation_function_forty_two_midpoint_coordinate_constraints,
    section_equation_function_six_distance_constraints,
    section_equation_function_thirty_one_point_coordinate_constraints,
    section_equation_native_constraints, section_equation_point_on_line_constraints,
    section_equation_polar_distance_constraints, section_equation_radius_dimension_constraints,
    section_equation_same_coordinate_constraints, section_equation_unsigned_distance_constraints,
};
use crate::feature::definitions::ScalarLane;
use crate::test_support::segment_table;
use crate::test_support::{blank_definition, variable_row};
use cadmpeg_ir::design::ids::SketchEntityId;
use cadmpeg_ir::design::stated_relation::SketchLocus;
use cadmpeg_ir::{
    design::ids::ParameterId,
    scalar::{Angle, Length},
};
use std::collections::BTreeSet;

#[test]
fn equation_native_fallback_retains_untyped_row_slots_and_activity() {
    let definition = crate::feature::definitions::FeatureDefinition {
        body: b"eqtn_arr\0\xf2\xf8\x02\xf7\x80\x9f\xfb\xe2\
                \xe0\x01id\0\x00\xf1\xf7\x80\x9f\xe2\
                \x01\x04\xf8\x03\xf6\x02\x03\xf6\xe2"
            .to_vec(),
        ..blank_definition(40, None)
    };
    let sketch = cadmpeg_ir::design::ids::SketchId::mint("creo:model:sketch#40")
        .expect("valid test fixture");
    let constraints = section_equation_native_constraints(&definition, &sketch, &BTreeSet::new())
        .expect("section_equation_native_constraints admitted");
    assert_eq!(constraints.len(), 1);
    let (constraint, offset) = &constraints[0];
    assert_eq!(*offset, 28);
    assert_eq!(
        constraint.id.as_str(),
        "creo:featdefs:sketch_constraint#40:equation:offset:28"
    );
    assert_eq!(constraint.active, Some(true));
    let SectionRelationKind::Native {
        native_kind,
        indexed,
        ..
    } = &constraint.kind
    else {
        panic!("equation fallback must be native");
    };
    assert_eq!(native_kind, "creo:equation:4");
    assert!(*indexed);
    assert!(
        (section_equation_native_constraints(&definition, &sketch, &BTreeSet::from([28])))
            .expect("section_equation_native_constraints admitted")
            .is_empty()
    );

    let mut disabled = definition;
    disabled.relations = Some(disabling_relations(1));
    let disabled_constraints =
        section_equation_native_constraints(&disabled, &sketch, &BTreeSet::new())
            .expect("section_equation_native_constraints admitted");
    assert_eq!(disabled_constraints[0].0.active, Some(false));
}

#[test]
fn equation_function_ten_transfers_axis_alignment_and_solves_missing_ordinate() {
    let mut definition = crate::feature::definitions::FeatureDefinition {
        segments: Some(segment_table(vec![
            indexed_segment(
                crate::feature::definitions::FeatureSegmentKind::Point(1),
                10,
            ),
            indexed_segment(
                crate::feature::definitions::FeatureSegmentKind::Point(2),
                11,
            ),
            indexed_segment(
                crate::feature::definitions::FeatureSegmentKind::Point(3),
                12,
            ),
        ])),
        ..equation_definition(
            b"eqtn_arr\0\xf2\xf8\x02\xf7\x80\x9f\xfb\xe2\
                \xe0\x01id\0\x00\xf1\xf7\x80\x9f\xe2\
                \x01\x0a\xf8\x07\x00\x01\x02\x03\x04\x05\x06\xf6\xe2",
            vec![
                variable_row(1, 1, Some(0.0)),
                variable_row(1, 2, Some(5.0)),
                variable_row(1, 3, Some(1.0)),
                variable_row(7, 0, Some(0.0)),
                variable_row(2, 1, Some(2.0)),
                variable_row(2, 2, Some(2.0)),
                variable_row(7, 1, Some(0.0)),
            ],
        )
    };
    let sketch = cadmpeg_ir::design::ids::SketchId::mint("creo:model:sketch#40")
        .expect("valid test fixture");
    let constraints = section_equation_same_coordinate_constraints(&definition, &sketch)
        .expect("section_equation_same_coordinate_constraints admitted");
    assert_eq!(constraints.len(), 1);
    assert_eq!(constraints[0].1, 28);
    assert_eq!(
        constraints[0].0.kind,
        SectionRelationKind::SameCoordinate {
            relation: crate::decode::section::relation::SameCoordinate::try_new(
                SketchLocus::Entity(
                    SketchEntityId::mint("creo:featdefs:sketch_entity#40:12",)
                        .expect("valid test fixture")
                ),
                SketchLocus::Entity(
                    SketchEntityId::mint("creo:featdefs:sketch_entity#40:10",)
                        .expect("valid test fixture")
                ),
                SectionAxis::V
            )
            .expect("valid test fixture")
        }
    );
    assert_eq!(
        crate::decode::with_service_context(|ctx| {
            crate::decode::sketch::coordinates::resolved_section_coordinates(ctx, &definition)
        })
        .expect("test section solve")
        .get(&3)
        .copied(),
        Some([Some(1.0), Some(2.0)])
    );

    definition.variables.as_mut().expect("variables").rows[3].value =
        crate::feature::definitions::ScalarLane::Value(0.25);
    assert!(
        section_equation_same_coordinate_constraints(&definition, &sketch)
            .expect("section_equation_same_coordinate_constraints admitted")
            .is_empty()
    );
    assert_eq!(
        (section_equation_native_constraints(&definition, &sketch, &BTreeSet::new()))
            .expect("section_equation_native_constraints admitted")
            .len(),
        1
    );

    definition.variables.as_mut().expect("variables").rows[3].value =
        crate::feature::definitions::ScalarLane::Value(0.0);
    definition.variables.as_mut().expect("variables").rows[2].value =
        crate::feature::definitions::ScalarLane::Undefined;
    assert!(
        section_equation_same_coordinate_constraints(&definition, &sketch)
            .expect("section_equation_same_coordinate_constraints admitted")
            .is_empty()
    );
    definition.variables.as_mut().expect("variables").rows[2].value =
        crate::feature::definitions::ScalarLane::Value(1.0);
    definition.variables.as_mut().expect("variables").rows[1].value =
        crate::feature::definitions::ScalarLane::Value(0.0);
    assert!(
        section_equation_same_coordinate_constraints(&definition, &sketch)
            .expect("section_equation_same_coordinate_constraints admitted")
            .is_empty()
    );

    let rows = &mut definition.variables.as_mut().expect("variables").rows;
    rows[0].variable_type = crate::feature::definitions::VariableType::V;
    rows[1].variable_type = crate::feature::definitions::VariableType::V;
    rows[1].value = crate::feature::definitions::ScalarLane::Value(5.0);
    rows[2].variable_type = crate::feature::definitions::VariableType::V;
    rows[4].variable_type = crate::feature::definitions::VariableType::U;
    rows[5].variable_type = crate::feature::definitions::VariableType::U;
    let constraints = section_equation_same_coordinate_constraints(&definition, &sketch)
        .expect("section_equation_same_coordinate_constraints admitted");
    assert_eq!(constraints.len(), 1);
    assert_eq!(
        constraints[0].0.kind,
        SectionRelationKind::SameCoordinate {
            relation: crate::decode::section::relation::SameCoordinate::try_new(
                SketchLocus::Entity(
                    SketchEntityId::mint("creo:featdefs:sketch_entity#40:12",)
                        .expect("valid test fixture")
                ),
                SketchLocus::Entity(
                    SketchEntityId::mint("creo:featdefs:sketch_entity#40:10",)
                        .expect("valid test fixture")
                ),
                SectionAxis::U
            )
            .expect("valid test fixture")
        }
    );
    assert_eq!(
        crate::decode::with_service_context(|ctx| {
            crate::decode::sketch::coordinates::resolved_section_coordinates(ctx, &definition)
        })
        .expect("test section solve")
        .get(&3)
        .copied(),
        Some([Some(2.0), Some(1.0)])
    );
}

#[test]
fn equation_function_two_emits_radius_dimension_constraint_with_incomplete_segment_table() {
    let definition = crate::feature::definitions::FeatureDefinition {
        segments: Some(crate::feature::definitions::FeatureSegmentTable {
            declared_count: 2,
            has_elided_prototype: false,
            entity_ref: None,
            rows: (vec![crate::feature::definitions::FeatureCircleSegment {
                center_id: 11,
                radius_ref: 42,
                external_id: 13,
                offset: 13,
            }])
            .into_iter()
            .map(crate::feature::segment_rows::SegmentRow::Circle)
            .collect(),
            offset: 0,
        }),
        dimensions: Some(crate::feature::definitions::FeatureDimensionTable {
            declared_count: 1,
            entity_ref: None,
            rows: vec![crate::feature::definitions::FeatureDimension {
                dimension_type: 3,
                value: crate::feature::definitions::DimensionValue::Resolved(5.0),
                value_body: Vec::new(),
                direction_byte: 0,
                auxiliary_value: None,
                auxiliary_body: Vec::new(),
                external_id: 100,
                references: None,
                offset: 0,
            }],
            offset: 0,
        }),
        ..equation_definition(
            b"eqtn_arr\0\xf2\xf8\x02\xf7\x80\x9f\xfb\xe2\
                \xe0\x01id\0\x00\xf1\xf7\x80\x9f\xe2\
                \x01\x02\xf8\x02\x00\x01\xf6\xe2",
            vec![variable_row(3, 42, None), variable_row(0, 0, Some(5.0))],
        )
    };
    let sketch = cadmpeg_ir::design::ids::SketchId::mint("creo:model:sketch#40")
        .expect("valid test fixture");
    let constraints = section_equation_radius_dimension_constraints(&definition, &sketch)
        .expect("section_equation_radius_dimension_constraints admitted");
    assert_eq!(constraints.len(), 1);
    assert_eq!(constraints[0].1, 28);
    assert_eq!(
        constraints[0].0.id.as_str(),
        "creo:featdefs:sketch_constraint#40:equation:1:radius:13"
    );
    assert_eq!(constraints[0].0.active, Some(true));
    assert_eq!(
        constraints[0].0.kind,
        SectionRelationKind::Radius {
            entity: SketchEntityId::mint("creo:featdefs:sketch_entity#40:13")
                .expect("valid test fixture"),
            parameter: ParameterId::mint("creo:featdefs:parameter#40:100")
                .expect("identity grammar"),
        }
    );

    let mut disabled = definition;
    disabled.relations = Some(disabling_relations(1));
    let disabled_constraints = section_equation_radius_dimension_constraints(&disabled, &sketch)
        .expect("section_equation_radius_dimension_constraints admitted");
    assert_eq!(disabled_constraints.len(), 1);
    assert_eq!(disabled_constraints[0].0.active, Some(false));
}

#[test]
fn equation_function_zero_emits_polar_distance_constraint() {
    let definition = crate::feature::definitions::FeatureDefinition {
        segments: Some(segment_table(vec![
            indexed_segment(
                crate::feature::definitions::FeatureSegmentKind::Line([1, 3]),
                10,
            ),
            indexed_segment(
                crate::feature::definitions::FeatureSegmentKind::Line([2, 4]),
                11,
            ),
        ])),
        ..equation_definition(
            b"eqtn_arr\0\xf2\xf8\x02\xf7\x80\x9f\xfb\xe2\
                \xe0\x01id\0\x00\xf1\xf7\x80\x9f\xe2\
                \x01\x00\xf8\x06\x00\x01\x02\x03\x04\x05\xf6\xe2",
            vec![
                variable_row(1, 1, Some(0.0)),
                variable_row(2, 1, Some(0.0)),
                variable_row(1, 2, Some(0.0)),
                variable_row(2, 2, Some(2.0)),
                variable_row(3, 9, Some(2.0)),
                variable_row(6, 10, Some(std::f64::consts::FRAC_PI_2)),
            ],
        )
    };
    let sketch = cadmpeg_ir::design::ids::SketchId::mint("creo:model:sketch#40")
        .expect("valid test fixture");
    let constraints = crate::decode::with_service_context(|ctx| {
        section_equation_polar_distance_constraints(ctx, &definition, &sketch)
    })
    .expect("test section solve");
    assert_eq!(constraints.len(), 1);
    assert_eq!(constraints[0].1, 28);
    assert_eq!(constraints[0].0.active, Some(true));
    assert_eq!(
        constraints[0].0.kind,
        SectionRelationKind::PolarDistance {
            first: SketchLocus::Start(
                SketchEntityId::mint("creo:featdefs:sketch_entity#40:10",)
                    .expect("valid test fixture")
            ),
            second: SketchLocus::Start(
                SketchEntityId::mint("creo:featdefs:sketch_entity#40:11",)
                    .expect("valid test fixture")
            ),
            distance: Length::new(2.0).expect("finite length fixture"),
            angle: Some(Angle::new(std::f64::consts::FRAC_PI_2).expect("finite angle fixture")),
            distance_parameter: None,
        }
    );

    let mut propagated_polar = definition.clone();
    propagated_polar.body = b"eqtn_arr\0\xf2\xf8\x03\xf7\x80\x9f\xfb\xe2\
            \xe0\x01id\0\x00\xf1\xf7\x80\x9f\xe2\
            \x01\x00\xf8\x06\x00\x01\x02\x03\x04\x05\xf6\xe2\
            \x02\x05\xf8\x03\x05\x06\x07\xf6\xe2"
        .to_vec();
    let variables = propagated_polar.variables.as_mut().expect("variables");
    variables.declared_count = 8;
    variables.rows[2].value = crate::feature::definitions::ScalarLane::Undefined;
    variables.rows[3].value = crate::feature::definitions::ScalarLane::Undefined;
    variables.rows[5].value = crate::feature::definitions::ScalarLane::Undefined;
    variables
        .rows
        .push(variable_row(6, 11, Some(std::f64::consts::FRAC_PI_2)));
    variables.rows.push(variable_row(5, 0, Some(0.0)));
    let propagated_constraints = crate::decode::with_service_context(|ctx| {
        section_equation_polar_distance_constraints(ctx, &propagated_polar, &sketch)
    })
    .expect("test section solve");
    assert_eq!(propagated_constraints.len(), 1);
    assert_eq!(
        propagated_constraints[0].0.kind,
        SectionRelationKind::PolarDistance {
            first: SketchLocus::Start(
                SketchEntityId::mint("creo:featdefs:sketch_entity#40:10",)
                    .expect("valid test fixture")
            ),
            second: SketchLocus::Start(
                SketchEntityId::mint("creo:featdefs:sketch_entity#40:11",)
                    .expect("valid test fixture")
            ),
            distance: Length::new(2.0).expect("finite length fixture"),
            angle: Some(Angle::new(std::f64::consts::FRAC_PI_2).expect("finite angle fixture")),
            distance_parameter: None,
        }
    );
    let mut conflicting_equality_polar = propagated_polar.clone();
    conflicting_equality_polar
        .variables
        .as_mut()
        .expect("variables")
        .rows[5]
        .value = crate::feature::definitions::ScalarLane::Value(0.0);
    assert!(crate::decode::with_service_context(
        |ctx| section_equation_polar_distance_constraints(
            ctx,
            &conflicting_equality_polar,
            &sketch
        )
    )
    .expect("test section solve")
    .is_empty());

    let mut disabled = definition;
    disabled.relations = Some(disabling_relations(1));
    let disabled_constraints = crate::decode::with_service_context(|ctx| {
        section_equation_polar_distance_constraints(ctx, &disabled, &sketch)
    })
    .expect("test section solve");
    assert_eq!(disabled_constraints.len(), 1);
    assert_eq!(disabled_constraints[0].0.active, Some(false));
}

#[test]
fn equation_function_six_emits_fixed_distance_constraint() {
    let definition = crate::feature::definitions::FeatureDefinition {
        segments: Some(segment_table(vec![
            indexed_segment(
                crate::feature::definitions::FeatureSegmentKind::Line([10, 12]),
                10,
            ),
            indexed_segment(
                crate::feature::definitions::FeatureSegmentKind::Line([11, 13]),
                11,
            ),
        ])),
        ..equation_definition(
            b"eqtn_arr\0\xf2\xf8\x02\xf7\x80\x9f\xfb\xe2\
                \xe0\x01id\0\x00\xf1\xf7\x80\x9f\xe2\
                \x01\x06\xf8\x05\x00\x01\x02\x03\x04\xf6\xe2",
            vec![
                variable_row(1, 10, Some(0.0)),
                variable_row(2, 10, Some(0.0)),
                variable_row(1, 11, Some(3.0)),
                variable_row(2, 11, Some(4.0)),
                variable_row(3, 20, Some(5.0)),
            ],
        )
    };
    let sketch = cadmpeg_ir::design::ids::SketchId::mint("creo:model:sketch#40")
        .expect("valid test fixture");
    let constraints = crate::decode::with_service_context(|ctx| {
        section_equation_function_six_distance_constraints(ctx, &definition, &sketch)
    })
    .expect("test section solve");
    assert_eq!(constraints.len(), 1);
    assert_eq!(constraints[0].1, 28);
    assert_eq!(constraints[0].0.active, Some(true));
    assert_eq!(
        constraints[0].0.kind,
        SectionRelationKind::DistanceLociValue {
            first: SketchLocus::Start(
                SketchEntityId::mint("creo:featdefs:sketch_entity#40:10")
                    .expect("valid test fixture")
            ),
            second: SketchLocus::Start(
                SketchEntityId::mint("creo:featdefs:sketch_entity#40:11")
                    .expect("valid test fixture")
            ),
            distance: Length::new(5.0).expect("finite length fixture"),
            parameter: None,
        }
    );

    let mut propagated_distance = definition.clone();
    propagated_distance.body = b"eqtn_arr\0\xf2\xf8\x03\xf7\x80\x9f\xfb\xe2\
            \xe0\x01id\0\x00\xf1\xf7\x80\x9f\xe2\
            \x01\x06\xf8\x05\x00\x01\x02\x03\x04\xf6\xe2\
            \x02\x02\xf8\x02\x04\x05\xf6\xe2"
        .to_vec();
    let variables = propagated_distance.variables.as_mut().expect("variables");
    variables.declared_count = 6;
    for row in &mut variables.rows[..4] {
        row.value = crate::feature::definitions::ScalarLane::Undefined;
        row.guess = crate::feature::definitions::ScalarLane::Undefined;
    }
    variables.rows[4].value = crate::feature::definitions::ScalarLane::Undefined;
    variables.rows.push(variable_row(3, 21, Some(5.0)));
    let propagated_constraints = crate::decode::with_service_context(|ctx| {
        section_equation_function_six_distance_constraints(ctx, &propagated_distance, &sketch)
    })
    .expect("test section solve");
    assert!(propagated_constraints.is_empty());
    let mut conflicting_equality_distance = propagated_distance.clone();
    conflicting_equality_distance
        .variables
        .as_mut()
        .expect("variables")
        .rows[4]
        .value = crate::feature::definitions::ScalarLane::Value(4.0);
    assert!(crate::decode::with_service_context(|ctx| {
        section_equation_function_six_distance_constraints(
            ctx,
            &conflicting_equality_distance,
            &sketch,
        )
    })
    .expect("test section solve")
    .is_empty());

    let mut disabled = definition;
    disabled.relations = Some(disabling_relations(1));
    let disabled_constraints = crate::decode::with_service_context(|ctx| {
        section_equation_function_six_distance_constraints(ctx, &disabled, &sketch)
    })
    .expect("test section solve");
    assert_eq!(disabled_constraints.len(), 1);
    assert_eq!(disabled_constraints[0].0.active, Some(false));
}

#[test]
fn equation_functions_thirty_one_and_forty_two_emit_coordinate_constraints() {
    let sketch = cadmpeg_ir::design::ids::SketchId::mint("creo:model:sketch#40")
        .expect("valid test fixture");
    let function_forty_two = crate::feature::definitions::FeatureDefinition {
        segments: Some(segment_table(vec![
            indexed_segment(
                crate::feature::definitions::FeatureSegmentKind::Line([10, 12]),
                30,
            ),
            indexed_segment(
                crate::feature::definitions::FeatureSegmentKind::Line([11, 13]),
                31,
            ),
        ])),
        ..equation_definition(
            b"eqtn_arr\0\xf2\xf8\x02\xf7\x80\x9f\xfb\xe2\
                \xe0\x01id\0\x00\xf1\xf7\x80\x9f\xe2\
                \x01\x2a\xf8\x03\x00\x01\x02\xf6\xe2",
            vec![
                variable_row(1, 10, Some(0.0)),
                variable_row(1, 11, Some(4.0)),
                variable_row(6, 20, Some(2.0)),
            ],
        )
    };
    let midpoint_constraints = crate::decode::with_service_context(|ctx| {
        section_equation_function_forty_two_midpoint_coordinate_constraints(
            ctx,
            &function_forty_two,
            &sketch,
        )
    })
    .expect("test section solve");
    assert_eq!(midpoint_constraints.len(), 1);
    assert_eq!(midpoint_constraints[0].1, 28);
    assert_eq!(midpoint_constraints[0].0.active, Some(true));
    assert_eq!(
        midpoint_constraints[0].0.kind,
        SectionRelationKind::MidpointCoordinate {
            first: SketchLocus::Start(
                SketchEntityId::mint("creo:featdefs:sketch_entity#40:30")
                    .expect("valid test fixture")
            ),
            second: SketchLocus::Start(
                SketchEntityId::mint("creo:featdefs:sketch_entity#40:31")
                    .expect("valid test fixture")
            ),
            axis: crate::decode::sketch::axis::SectionAxis::U,
            value: Length::new(2.0).expect("finite length fixture"),
        }
    );

    let mut propagated_midpoint = function_forty_two.clone();
    propagated_midpoint.body = b"eqtn_arr\0\xf2\xf8\x03\xf7\x80\x9f\xfb\xe2\
            \xe0\x01id\0\x00\xf1\xf7\x80\x9f\xe2\
            \x01\x2a\xf8\x03\x00\x01\x02\xf6\xe2\
            \x02\x05\xf8\x03\x02\x03\x04\xf6\xe2"
        .to_vec();
    let variables = propagated_midpoint.variables.as_mut().expect("variables");
    variables.declared_count = 5;
    variables.rows[2].value = crate::feature::definitions::ScalarLane::Undefined;
    variables.rows.push(variable_row(6, 21, Some(2.0)));
    variables.rows.push(variable_row(5, 0, Some(0.0)));
    let propagated_constraints = crate::decode::with_service_context(|ctx| {
        section_equation_function_forty_two_midpoint_coordinate_constraints(
            ctx,
            &propagated_midpoint,
            &sketch,
        )
    })
    .expect("test section solve");
    assert_eq!(propagated_constraints.len(), 1);
    assert_eq!(
        propagated_constraints[0].0.kind,
        SectionRelationKind::MidpointCoordinate {
            first: SketchLocus::Start(
                SketchEntityId::mint("creo:featdefs:sketch_entity#40:30")
                    .expect("valid test fixture")
            ),
            second: SketchLocus::Start(
                SketchEntityId::mint("creo:featdefs:sketch_entity#40:31")
                    .expect("valid test fixture")
            ),
            axis: crate::decode::sketch::axis::SectionAxis::U,
            value: Length::new(2.0).expect("finite length fixture"),
        }
    );
    let mut conflicting_equality_midpoint = propagated_midpoint.clone();
    let variables = conflicting_equality_midpoint
        .variables
        .as_mut()
        .expect("variables");
    variables.rows[2].value = crate::feature::definitions::ScalarLane::Value(2.0);
    variables.rows[3].value = crate::feature::definitions::ScalarLane::Value(3.0);
    assert!(crate::decode::with_service_context(|ctx| {
        section_equation_function_forty_two_midpoint_coordinate_constraints(
            ctx,
            &conflicting_equality_midpoint,
            &sketch,
        )
    })
    .expect("test section solve")
    .is_empty());
    let mut conflicting_midpoint = function_forty_two;
    conflicting_midpoint
        .variables
        .as_mut()
        .expect("variables")
        .rows[2]
        .value = crate::feature::definitions::ScalarLane::Value(3.0);
    assert!(crate::decode::with_service_context(|ctx| {
        section_equation_function_forty_two_midpoint_coordinate_constraints(
            ctx,
            &conflicting_midpoint,
            &sketch,
        )
    })
    .expect("test section solve")
    .is_empty());

    let function_thirty_one = crate::feature::definitions::FeatureDefinition {
        segments: Some(segment_table(vec![indexed_segment(
            crate::feature::definitions::FeatureSegmentKind::Line([10, 12]),
            30,
        )])),
        ..equation_definition(
            b"eqtn_arr\0\xf2\xf8\x02\xf7\x80\x9f\xfb\xe2\
                \xe0\x01id\0\x00\xf1\xf7\x80\x9f\xe2\
                \x01\x1f\xf8\x04\x00\x01\x02\x03\xf6\xe2",
            vec![
                variable_row(1, 10, Some(2.0)),
                variable_row(2, 10, Some(1.0)),
                variable_row(6, 20, Some(2.0)),
                variable_row(6, 21, Some(1.0)),
            ],
        )
    };
    let point_constraints = crate::decode::with_service_context(|ctx| {
        section_equation_function_thirty_one_point_coordinate_constraints(
            ctx,
            &function_thirty_one,
            &sketch,
        )
    })
    .expect("test section solve");
    assert_eq!(point_constraints.len(), 1);
    assert_eq!(point_constraints[0].1, 28);
    assert_eq!(point_constraints[0].0.active, Some(true));
    assert_eq!(
        point_constraints[0].0.kind,
        SectionRelationKind::PointCoordinateValues {
            point: SketchLocus::Start(
                SketchEntityId::mint("creo:featdefs:sketch_entity#40:30")
                    .expect("valid test fixture")
            ),
            values: [
                Length::new(2.0).expect("finite length fixture"),
                Length::new(1.0).expect("finite length fixture")
            ],
        }
    );

    let mut propagated_point = function_thirty_one.clone();
    propagated_point.body = b"eqtn_arr\0\xf2\xf8\x03\xf7\x80\x9f\xfb\xe2\
            \xe0\x01id\0\x00\xf1\xf7\x80\x9f\xe2\
            \x01\x1f\xf8\x04\x00\x01\x02\x03\xf6\xe2\
            \x02\x05\xf8\x03\x02\x04\x05\xf6\xe2"
        .to_vec();
    let variables = propagated_point.variables.as_mut().expect("variables");
    variables.declared_count = 6;
    variables.rows[2].value = crate::feature::definitions::ScalarLane::Undefined;
    variables.rows.push(variable_row(6, 22, Some(2.0)));
    variables.rows.push(variable_row(5, 0, Some(0.0)));
    let propagated_constraints = crate::decode::with_service_context(|ctx| {
        section_equation_function_thirty_one_point_coordinate_constraints(
            ctx,
            &propagated_point,
            &sketch,
        )
    })
    .expect("test section solve");
    assert_eq!(propagated_constraints.len(), 1);
    assert_eq!(
        propagated_constraints[0].0.kind,
        SectionRelationKind::PointCoordinateValues {
            point: SketchLocus::Start(
                SketchEntityId::mint("creo:featdefs:sketch_entity#40:30")
                    .expect("valid test fixture")
            ),
            values: [
                Length::new(2.0).expect("finite length fixture"),
                Length::new(1.0).expect("finite length fixture")
            ],
        }
    );
    let mut conflicting_equality_point = propagated_point.clone();
    let variables = conflicting_equality_point
        .variables
        .as_mut()
        .expect("variables");
    variables.rows[2].value = crate::feature::definitions::ScalarLane::Value(2.0);
    variables.rows[4].value = crate::feature::definitions::ScalarLane::Value(3.0);
    assert!(crate::decode::with_service_context(|ctx| {
        section_equation_function_thirty_one_point_coordinate_constraints(
            ctx,
            &conflicting_equality_point,
            &sketch,
        )
    })
    .expect("test section solve")
    .is_empty());
    let mut conflicting_point = function_thirty_one;
    conflicting_point
        .variables
        .as_mut()
        .expect("variables")
        .rows[0]
        .value = crate::feature::definitions::ScalarLane::Value(3.0);
    assert!(crate::decode::with_service_context(|ctx| {
        section_equation_function_thirty_one_point_coordinate_constraints(
            ctx,
            &conflicting_point,
            &sketch,
        )
    })
    .expect("test section solve")
    .is_empty());
}

#[test]
fn equation_function_thirty_three_emits_equal_distance_pairs() {
    let row = |variable_type, key| variable_row(variable_type, key, Some(0.0));
    let definition = crate::feature::definitions::FeatureDefinition {
        segments: Some(segment_table(vec![
            indexed_segment(
                crate::feature::definitions::FeatureSegmentKind::Line([1, 2]),
                10,
            ),
            indexed_segment(
                crate::feature::definitions::FeatureSegmentKind::Line([3, 4]),
                11,
            ),
        ])),
        ..equation_definition(
            b"eqtn_arr\0\xf2\xf8\x02\xf7\x80\x9f\xfb\xe2\
                \xe0\x01id\0\x00\xf1\xf7\x80\x9f\xe2\
                \x01\x21\xf8\x09\x00\x01\x02\x03\x04\x05\x06\x07\x08\xf6\xe2",
            vec![
                row(1, 1),
                row(2, 1),
                row(1, 2),
                row(2, 2),
                row(1, 3),
                row(2, 3),
                row(1, 4),
                row(2, 4),
                row(7, 0),
            ],
        )
    };
    let sketch = cadmpeg_ir::design::ids::SketchId::mint("creo:model:sketch#40")
        .expect("valid test fixture");
    let constraints = section_equation_equal_distance_constraints(&definition, &sketch)
        .expect("section_equation_equal_distance_constraints admitted");
    assert_eq!(constraints.len(), 1);
    assert_eq!(
        constraints[0].0.id.as_str(),
        "creo:featdefs:sketch_constraint#40:equation:1"
    );
    assert_eq!(constraints[0].0.active, Some(true));
    assert_eq!(
        constraints[0].0.kind,
        SectionRelationKind::EqualDistance {
            first: LocusPair {
                first: SketchLocus::Start(
                    SketchEntityId::mint("creo:featdefs:sketch_entity#40:10",)
                        .expect("valid test fixture")
                ),
                second: SketchLocus::End(
                    SketchEntityId::mint("creo:featdefs:sketch_entity#40:10",)
                        .expect("valid test fixture")
                ),
            },
            second: LocusPair {
                first: SketchLocus::Start(
                    SketchEntityId::mint("creo:featdefs:sketch_entity#40:11",)
                        .expect("valid test fixture")
                ),
                second: SketchLocus::End(
                    SketchEntityId::mint("creo:featdefs:sketch_entity#40:11",)
                        .expect("valid test fixture")
                ),
            },
        }
    );

    let mut disabled = definition;
    disabled.relations = Some(disabling_relations(1));
    let disabled_constraints = section_equation_equal_distance_constraints(&disabled, &sketch)
        .expect("section_equation_equal_distance_constraints admitted");
    assert_eq!(disabled_constraints.len(), 1);
    assert_eq!(disabled_constraints[0].0.active, Some(false));
}

#[test]
fn equation_function_thirty_five_emits_point_on_line() {
    let definition = crate::feature::definitions::FeatureDefinition {
        segments: Some(segment_table(vec![
            indexed_segment(
                crate::feature::definitions::FeatureSegmentKind::Line([1, 2]),
                10,
            ),
            indexed_segment(
                crate::feature::definitions::FeatureSegmentKind::Point(3),
                12,
            ),
        ])),
        ..equation_definition(
            b"eqtn_arr\0\xf2\xf8\x02\xf7\x80\x9f\xfb\xe2\
                \xe0\x01id\0\x00\xf1\xf7\x80\x9f\xe2\
                \x01\x23\xf8\x09\x00\x01\x02\x03\x04\x05\x06\x07\x08\xf6\xe2",
            vec![
                variable_row(1, 3, None),
                variable_row(2, 3, None),
                variable_row(1, 1, Some(0.0)),
                variable_row(2, 1, Some(0.0)),
                variable_row(1, 2, Some(10.0)),
                variable_row(2, 2, Some(0.0)),
                variable_row(4, 0, Some(0.0)),
                variable_row(5, 0, Some(0.0)),
                variable_row(5, 1, Some(0.0)),
            ],
        )
    };
    let sketch = cadmpeg_ir::design::ids::SketchId::mint("creo:model:sketch#40")
        .expect("valid test fixture");
    let constraints = section_equation_point_on_line_constraints(&definition, &sketch)
        .expect("section_equation_point_on_line_constraints admitted");
    assert_eq!(constraints.len(), 1);
    assert_eq!(
        constraints[0].0.id.as_str(),
        "creo:featdefs:sketch_constraint#40:equation:1"
    );
    assert_eq!(constraints[0].0.active, Some(true));
    assert_eq!(
        constraints[0].0.kind,
        SectionRelationKind::PointOnObject {
            point: SketchLocus::Entity(
                SketchEntityId::mint("creo:featdefs:sketch_entity#40:12",)
                    .expect("valid test fixture")
            ),
            entity: SketchEntityId::mint("creo:featdefs:sketch_entity#40:10")
                .expect("valid test fixture"),
        }
    );

    let mut reference_line_definition = definition.clone();
    let segments = reference_line_definition
        .segments
        .as_mut()
        .expect("segments");
    segments.rows.edit_ordinary(|rows| {
        rows.retain(|segment| {
            matches!(
                segment.kind,
                crate::feature::definitions::FeatureSegmentKind::Point(_)
            )
        });
    });
    segments.rows.edit_reference_lines(|rows| {
        *rows = vec![crate::feature::definitions::FeatureReferenceLineSegment {
            directions: [None; 3],
            point_ids: [Some(1), Some(2)],
            vertical_horizontal: None,
            external_id: 10,
            offset: 10,
        }];
    });
    let reference_line_constraints =
        section_equation_point_on_line_constraints(&reference_line_definition, &sketch)
            .expect("section_equation_point_on_line_constraints admitted");
    assert_eq!(reference_line_constraints.len(), 1);
    assert_eq!(reference_line_constraints[0].0.kind, constraints[0].0.kind);

    let mut disabled = definition;
    disabled.relations = Some(disabling_relations(1));
    let disabled_constraints = section_equation_point_on_line_constraints(&disabled, &sketch)
        .expect("section_equation_point_on_line_constraints admitted");
    assert_eq!(disabled_constraints.len(), 1);
    assert_eq!(disabled_constraints[0].0.active, Some(false));
}

#[test]
fn equation_function_three_emits_parameterized_coordinate_distance() {
    let dimension = crate::feature::definitions::FeatureDimension {
        dimension_type: 1,
        value: crate::feature::definitions::DimensionValue::Resolved(10.0),
        value_body: Vec::new(),
        direction_byte: 0,
        auxiliary_value: None,
        auxiliary_body: Vec::new(),
        external_id: 27,
        references: None,
        offset: 0,
    };
    let definition = crate::feature::definitions::FeatureDefinition {
        segments: Some(segment_table(vec![indexed_segment(
            crate::feature::definitions::FeatureSegmentKind::Line([1, 2]),
            10,
        )])),
        dimensions: Some(crate::feature::definitions::FeatureDimensionTable {
            declared_count: 1,
            entity_ref: None,
            rows: vec![dimension],
            offset: 0,
        }),
        ..equation_definition(
            b"eqtn_arr\0\xf2\xf8\x02\xf7\x80\x9f\xfb\xe2\
                \xe0\x01id\0\x00\xf1\xf7\x80\x9f\xe2\
                \x01\x03\xf8\x03\x00\x01\x02\xf6\xe2",
            vec![
                variable_row(1, 1, Some(0.0)),
                variable_row(1, 2, Some(10.0)),
                variable_row(0, 0, Some(10.0)),
            ],
        )
    };
    let sketch = cadmpeg_ir::design::ids::SketchId::mint("creo:model:sketch#40")
        .expect("valid test fixture");
    let constraints = section_equation_unsigned_distance_constraints(&definition, &sketch)
        .expect("section_equation_unsigned_distance_constraints admitted");
    assert_eq!(constraints.len(), 1);
    assert_eq!(
        constraints[0].0.id.as_str(),
        "creo:featdefs:sketch_constraint#40:equation:1"
    );
    assert_eq!(constraints[0].0.active, Some(true));
    assert_eq!(
        constraints[0].0.kind,
        SectionRelationKind::HorizontalDistance {
            first: SketchLocus::Start(
                SketchEntityId::mint("creo:featdefs:sketch_entity#40:10",)
                    .expect("valid test fixture")
            ),
            second: SketchLocus::End(
                SketchEntityId::mint("creo:featdefs:sketch_entity#40:10",)
                    .expect("valid test fixture")
            ),
            parameter: ParameterId::mint("creo:featdefs:parameter#40:27")
                .expect("identity grammar"),
        }
    );

    let mut vertical = definition.clone();
    let variables = vertical.variables.as_mut().expect("variables");
    variables.rows[0].variable_type = crate::feature::definitions::VariableType::V;
    variables.rows[1].variable_type = crate::feature::definitions::VariableType::V;
    assert!(matches!(
        &(section_equation_unsigned_distance_constraints(&vertical, &sketch))
            .expect("section_equation_unsigned_distance_constraints admitted")[0]
            .0
            .kind,
        SectionRelationKind::VerticalDistance { .. }
    ));

    let mut disabled = definition;
    disabled.relations = Some(disabling_relations(1));
    let disabled_constraints = section_equation_unsigned_distance_constraints(&disabled, &sketch)
        .expect("section_equation_unsigned_distance_constraints admitted");
    assert_eq!(disabled_constraints.len(), 1);
    assert_eq!(disabled_constraints[0].0.active, Some(false));
}

#[test]
fn equation_function_forty_three_emits_parameterized_axis_distance() {
    let definition =
        |second: [f64; 2], dimension_value| crate::feature::definitions::FeatureDefinition {
            segments: Some(segment_table(vec![indexed_segment(
                crate::feature::definitions::FeatureSegmentKind::Line([1, 2]),
                10,
            )])),
            dimensions: Some(crate::feature::definitions::FeatureDimensionTable {
                declared_count: 1,
                entity_ref: None,
                rows: vec![crate::feature::definitions::FeatureDimension {
                    dimension_type: 1,
                    value: crate::feature::definitions::DimensionValue::Resolved(dimension_value),
                    value_body: Vec::new(),
                    direction_byte: 0,
                    auxiliary_value: None,
                    auxiliary_body: Vec::new(),
                    external_id: 27,
                    references: None,
                    offset: 0,
                }],
                offset: 0,
            }),
            ..equation_definition(
                b"eqtn_arr\0\xf2\xf8\x02\xf7\x80\x9f\xfb\xe2\
                \xe0\x01id\0\x00\xf1\xf7\x80\x9f\xe2\
                \x01\x2b\xf8\x08\x00\x01\x02\x03\x04\x05\x06\x07\xf6\xe2",
                vec![
                    variable_row(1, 1, Some(0.0)),
                    variable_row(2, 1, Some(0.0)),
                    variable_row(1, 2, Some(second[0])),
                    variable_row(2, 2, Some(second[1])),
                    variable_row(4, 0, Some(0.0)),
                    variable_row(5, 0, Some(0.0)),
                    variable_row(0, 0, Some(10.0)),
                    variable_row(5, 1, Some(0.0)),
                ],
            )
        };
    let sketch = cadmpeg_ir::design::ids::SketchId::mint("creo:model:sketch#40")
        .expect("valid test fixture");
    let horizontal = crate::decode::with_service_context(|ctx| {
        section_equation_axis_distance_constraints(ctx, &definition([10.0, 0.0], 10.0), &sketch)
    })
    .expect("test section solve");
    assert_eq!(horizontal.len(), 1);
    assert_eq!(horizontal[0].0.active, Some(true));
    assert_eq!(
        horizontal[0].0.kind,
        SectionRelationKind::HorizontalDistance {
            first: SketchLocus::Start(
                SketchEntityId::mint("creo:featdefs:sketch_entity#40:10")
                    .expect("valid test fixture")
            ),
            second: SketchLocus::End(
                SketchEntityId::mint("creo:featdefs:sketch_entity#40:10")
                    .expect("valid test fixture")
            ),
            parameter: ParameterId::mint("creo:featdefs:parameter#40:27")
                .expect("identity grammar"),
        }
    );

    let vertical = crate::decode::with_service_context(|ctx| {
        section_equation_axis_distance_constraints(ctx, &definition([0.0, 10.0], 10.0), &sketch)
    })
    .expect("test section solve");
    assert!(matches!(
        vertical.first().map(|constraint| &constraint.0.kind),
        Some(SectionRelationKind::VerticalDistance { .. })
    ));

    let mut missing = definition([10.0, 0.0], 10.0);
    let distance = &mut missing.variables.as_mut().expect("variables").rows[6];
    distance.value = ScalarLane::Undefined;
    distance.guess = ScalarLane::Undefined;
    assert_eq!(
        crate::decode::with_service_context(|ctx| section_equation_axis_distance_constraints(
            ctx, &missing, &sketch
        ))
        .expect("test section solve")
        .len(),
        1
    );

    assert!(
        crate::decode::with_service_context(|ctx| section_equation_axis_distance_constraints(
            ctx,
            &definition([10.0, 0.0], 9.0),
            &sketch,
        ))
        .expect("test section solve")
        .is_empty()
    );

    let mut disabled = definition([10.0, 0.0], 10.0);
    disabled.relations = Some(disabling_relations(1));
    let disabled_constraints = crate::decode::with_service_context(|ctx| {
        section_equation_axis_distance_constraints(ctx, &disabled, &sketch)
    })
    .expect("test section solve");
    assert_eq!(disabled_constraints.len(), 1);
    assert_eq!(disabled_constraints[0].0.active, Some(false));
}
