// SPDX-License-Identifier: Apache-2.0

use super::super::{disabling_relations, equation_definition};
use crate::decode::sketch::coordinates::resolved_section_coordinates;
use crate::decode::sketch::equations_scalar::resolved_section_scalar_values;
use crate::decode::sketch::radii::resolved_section_radii;
use crate::feature::definitions::ScalarLane;
use crate::test_support::variable_row;

#[test]
fn equation_function_six_derives_positive_point_distance() {
    let definition = |radius| {
        equation_definition(
            b"eqtn_arr\0\xf2\xf8\x02\xf7\x80\x9f\xfb\xe2\
                \xe0\x01id\0\x00\xf1\xf7\x80\x9f\xe2\
                \x01\x06\xf8\x05\x00\x01\x02\x03\x04\xf6\xe2",
            vec![
                variable_row(1, 10, Some(0.0)),
                variable_row(2, 10, Some(0.0)),
                variable_row(1, 11, Some(3.0)),
                variable_row(2, 11, Some(4.0)),
                variable_row(3, 20, radius),
            ],
        )
    };

    assert_eq!(
        crate::decode::with_service_context(|ctx| resolved_section_scalar_values(
            ctx,
            &definition(None)
        ))
        .expect("test section solve")
        .get(&(crate::feature::definitions::VariableType::Radius, 20)),
        Some(&5.0)
    );
    assert_eq!(
        crate::decode::with_service_context(|ctx| resolved_section_radii(ctx, &definition(None)))
            .expect("test section solve")
            .get(&20),
        Some(&5.0)
    );
    assert!(
        !crate::decode::with_service_context(|ctx| resolved_section_scalar_values(
            ctx,
            &definition(Some(6.0))
        ))
        .expect("test section solve")
        .contains_key(&(crate::feature::definitions::VariableType::Radius, 20))
    );
    assert_eq!(
        crate::decode::with_service_context(|ctx| resolved_section_radii(
            ctx,
            &definition(Some(6.0))
        ))
        .expect("test section solve")
        .get(&20),
        Some(&6.0)
    );

    let mut stored_without_coordinates = definition(Some(5.0));
    for row in &mut stored_without_coordinates
        .variables
        .as_mut()
        .expect("variables")
        .rows[..4]
    {
        row.value = crate::feature::definitions::ScalarLane::Undefined;
        row.guess = crate::feature::definitions::ScalarLane::Undefined;
    }
    assert!(
        !crate::decode::with_service_context(|ctx| resolved_section_scalar_values(
            ctx,
            &stored_without_coordinates
        ))
        .expect("test section solve")
        .contains_key(&(crate::feature::definitions::VariableType::Radius, 20))
    );
}

#[test]
fn equation_function_forty_three_derives_unique_axis_distance_scalar() {
    let definition = |first: [f64; 2], second: [f64; 2], distance| {
        equation_definition(
            b"eqtn_arr\0\xf2\xf8\x02\xf7\x80\x9f\xfb\xe2\
                    \xe0\x01id\0\x00\xf1\xf7\x80\x9f\xe2\
                    \x01\x2b\xf8\x08\x00\x01\x02\x03\x04\x05\x06\x07\xf6\xe2",
            vec![
                variable_row(1, 10, Some(first[0])),
                variable_row(2, 10, Some(first[1])),
                variable_row(1, 11, Some(second[0])),
                variable_row(2, 11, Some(second[1])),
                variable_row(4, 2, Some(0.0)),
                variable_row(5, 0, Some(0.0)),
                variable_row(0, 20, distance),
                variable_row(5, 1, Some(0.0)),
            ],
        )
    };

    assert_eq!(
        crate::decode::with_service_context(|ctx| resolved_section_scalar_values(
            ctx,
            &definition([0.0, 0.0], [3.0, 0.0], None)
        ))
        .expect("test section solve")
        .get(&(crate::feature::definitions::VariableType::Dimension, 20)),
        Some(&3.0)
    );
    assert_eq!(
        crate::decode::with_service_context(|ctx| resolved_section_scalar_values(
            ctx,
            &definition([0.0, 0.0], [3.0, 4.0], Some(4.0))
        ))
        .expect("test section solve")
        .get(&(crate::feature::definitions::VariableType::Dimension, 20)),
        Some(&4.0)
    );
    assert!(
        !crate::decode::with_service_context(|ctx| resolved_section_scalar_values(
            ctx,
            &definition([0.0, 0.0], [3.0, 4.0], None)
        ))
        .expect("test section solve")
        .contains_key(&(crate::feature::definitions::VariableType::Dimension, 20))
    );
    assert!(
        !crate::decode::with_service_context(|ctx| resolved_section_scalar_values(
            ctx,
            &definition([0.0, 0.0], [3.0, 4.0], Some(5.0))
        ))
        .expect("test section solve")
        .contains_key(&(crate::feature::definitions::VariableType::Dimension, 20))
    );
    assert!(
        !crate::decode::with_service_context(|ctx| resolved_section_scalar_values(
            ctx,
            &definition([0.0, 0.0], [3.0, 3.0], Some(3.0))
        ))
        .expect("test section solve")
        .contains_key(&(crate::feature::definitions::VariableType::Dimension, 20))
    );

    let mut invalid_auxiliary = definition([0.0, 0.0], [3.0, 0.0], None);
    invalid_auxiliary
        .variables
        .as_mut()
        .expect("variables")
        .rows[5]
        .value = crate::feature::definitions::ScalarLane::Value(1.0);
    assert!(
        !crate::decode::with_service_context(|ctx| resolved_section_scalar_values(
            ctx,
            &invalid_auxiliary
        ))
        .expect("test section solve")
        .contains_key(&(crate::feature::definitions::VariableType::Dimension, 20))
    );
}

#[test]
fn equation_function_three_solves_unique_unsigned_coordinate_distance() {
    let dimension = |value| crate::feature::definitions::FeatureDimension {
        dimension_type: 1,
        value: crate::feature::definitions::DimensionValue::Resolved(value),
        value_body: Vec::new(),
        direction_byte: 0,
        auxiliary_value: None,
        auxiliary_body: Vec::new(),
        external_id: 0,
        references: None,
        offset: 0,
    };
    let definition = crate::feature::definitions::FeatureDefinition {
        dimensions: Some(crate::feature::definitions::FeatureDimensionTable {
            declared_count: 2,
            entity_ref: None,
            rows: vec![dimension(5.0), dimension(5.0)],
            offset: 0,
        }),
        ..equation_definition(
            b"eqtn_arr\0\xf2\xf8\x03\xf7\x80\x9f\xfb\xe2\
                \xe0\x01id\0\x00\xf1\xf7\x80\x9f\xe2\
                \x01\x03\xf8\x03\x00\x01\x03\xf6\xe2\
                \x02\x03\xf8\x03\x01\x02\x04\xf6\xe2",
            vec![
                variable_row(1, 1, Some(0.0)),
                variable_row(1, 2, None),
                variable_row(1, 3, Some(10.0)),
                variable_row(0, 0, Some(5.0)),
                variable_row(0, 1, Some(5.0)),
            ],
        )
    };

    assert_eq!(
        crate::decode::with_service_context(|ctx| resolved_section_coordinates(ctx, &definition))
            .expect("test section solve")
            .get(&2),
        Some(&[Some(5.0), None])
    );

    let mut missing_inline = definition.clone();
    let missing_scalar = &mut missing_inline.variables.as_mut().expect("variables").rows[3];
    missing_scalar.value = ScalarLane::Undefined;
    missing_scalar.guess = ScalarLane::Undefined;
    assert!(
        !crate::decode::with_service_context(|ctx| resolved_section_scalar_values(
            ctx,
            &missing_inline
        ))
        .expect("test section solve")
        .contains_key(&(crate::feature::definitions::VariableType::Dimension, 0))
    );

    let equation_id =
        { crate::feature::definitions::equation_table(&definition.body, 0, definition.body.len()) }
            .expect("equation table admitted")
            .rows
            .iter()
            .find(|equation| equation.function_id == 3)
            .expect("function-three equation")
            .equation_id;
    let mut disabled_equation = definition.clone();
    disabled_equation.relations = Some(disabling_relations(equation_id));
    assert!(
        !crate::decode::with_service_context(|ctx| resolved_section_coordinates(
            ctx,
            &disabled_equation
        ))
        .expect("test section solve")
        .contains_key(&2)
    );

    let mut mismatched = definition;
    mismatched
        .dimensions
        .as_mut()
        .expect("dimension table")
        .rows[0]
        .value = crate::feature::definitions::DimensionValue::Resolved(6.0);
    assert!(
        !crate::decode::with_service_context(|ctx| resolved_section_coordinates(ctx, &mismatched))
            .expect("test section solve")
            .contains_key(&2)
    );
}

#[test]
fn equation_function_thirty_three_solves_unique_equal_line_length_coordinate() {
    let definition = equation_definition(
        b"eqtn_arr\0\xf2\xf8\x02\xf7\x80\x9f\xfb\xe2\
                \xe0\x01id\0\x00\xf1\xf7\x80\x9f\xe2\
                \x01\x21\xf8\x09\x00\x01\x02\x03\x04\x05\x06\x07\x08\xf6\xe2",
        vec![
            variable_row(1, 1, Some(0.0)),
            variable_row(2, 1, Some(0.0)),
            variable_row(1, 2, Some(0.0)),
            variable_row(2, 2, Some(4.0)),
            variable_row(1, 3, Some(0.0)),
            variable_row(2, 3, Some(0.0)),
            variable_row(1, 4, None),
            variable_row(2, 4, Some(4.0)),
            variable_row(7, 5, Some(0.0)),
        ],
    );

    assert_eq!(
        crate::decode::with_service_context(|ctx| resolved_section_coordinates(ctx, &definition))
            .expect("test section solve")
            .get(&4),
        Some(&[Some(0.0), Some(4.0)])
    );

    let mut ambiguous = definition.clone();
    ambiguous.variables.as_mut().expect("variables").rows[7].value =
        crate::feature::definitions::ScalarLane::Value(0.0);
    assert_eq!(
        crate::decode::with_service_context(|ctx| resolved_section_coordinates(ctx, &ambiguous))
            .expect("test section solve")
            .get(&4),
        Some(&[None, Some(0.0)])
    );

    let mut nonzero_auxiliary = definition;
    nonzero_auxiliary
        .variables
        .as_mut()
        .expect("variables")
        .rows[8]
        .value = crate::feature::definitions::ScalarLane::Value(1.0);
    assert_eq!(
        crate::decode::with_service_context(|ctx| resolved_section_coordinates(
            ctx,
            &nonzero_auxiliary
        ))
        .expect("test section solve")
        .get(&4),
        Some(&[None, Some(4.0)])
    );
}
