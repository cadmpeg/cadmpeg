// SPDX-License-Identifier: Apache-2.0
#![allow(clippy::unwrap_used)]

use super::*;
use crate::loss::SolidEdgeLossCode;
use crate::test_support::sketch_items::{sketch_formula, sketch_names};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::parameter::{ParameterDefinition, ParameterOwner, ParameterValue};
use cadmpeg_ir::design::units::{Quantity, ValueKind};

pub(super) fn charges(result: &DecodeResult, code: SolidEdgeLossCode) -> bool {
    result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == code.note("").code)
}

fn dimension_doc(
    mut dimension: Vec<u8>,
    driven: bool,
    extra: Vec<(u32, &str, Vec<u8>)>,
) -> DecodeResult {
    dimension[15 - 8] = u8::from(!driven);
    let mut objects = vec![
        (200, "CLSID_JLine2d", line_body(0.0, 0.0, 0.01, 0.0)),
        (201, "CLSID_JLine2d", line_body(0.0, 0.0, 0.0, 0.01)),
        (300, "CLSID_JDim", dimension),
    ];
    let mut members = vec![200, 201, 300];
    members.extend(
        extra
            .iter()
            .filter(|(_, class, _)| matches!(*class, "CLSID_JDim" | "CLSID_JLine2d"))
            .map(|(member, _, _)| *member),
    );
    objects.extend(extra);
    decode(build_doc(&members, objects))
}

#[test]
fn driving_dimension_links_its_named_parameter_and_both_operands_under_edit() {
    let result = dimension_doc(
        dim_body(1, 144, &[(200, 1), (200, 2)], 0.01, 466),
        false,
        vec![(400, "Name Manager object", sketch_names(&[(300, "width")]))],
    );
    let ir = result.ir();
    let parameter = ir
        .design
        .parameters
        .iter()
        .find(|parameter| {
            parameter
                .name
                .as_ref()
                .is_some_and(|name| name.as_str() == "width")
        })
        .unwrap();
    assert_eq!(parameter.kind, Some(ValueKind::Quantity(Quantity::LENGTH)));
    let SketchRelation::Distance {
        a: Operand::Entity(a),
        b: Operand::Entity(b),
        value: Dimension::Parameter(id),
        ..
    } = &ir.design.sketch_constraints[0].relation
    else {
        panic!()
    };
    assert_eq!(id, &parameter.id);
    assert_ne!(a, b);
    for operand in [a, b] {
        let entity = ir
            .design
            .sketch_entities
            .iter()
            .find(|entity| &entity.id == operand)
            .unwrap();
        assert_eq!(entity.roles.len(), 1);
        assert!(entity.roles[0].of.as_str().ends_with("#200"));
    }
    assert!(
        matches!(&parameter.owner, Some(ParameterOwner::Feature(owner)) if owner == &ir.design.sketches[0].owner)
    );
    let mut edited = ir.clone();
    let id = id.clone();
    let mut editor = cadmpeg_check::edit::Editor::new(
        &mut edited,
        &cadmpeg_ir::report::strictness::Strictness::default(),
    )
    .unwrap();
    editor
        .set_dimension(
            &id,
            cadmpeg_ir::changes::Literal::Number {
                value: cadmpeg_ir::scalar::FiniteReal::new(0.02).unwrap(),
                unit: cadmpeg_ir::design::units::UnitSymbol::M.into(),
            },
        )
        .unwrap();
    drop(editor);
    let SketchRelation::Distance { value, .. } = &edited.design.sketch_constraints[0].relation
    else {
        panic!()
    };
    assert!((edited.dimension_value(value).unwrap().unwrap().get() - 20.0).abs() < 1e-9);
}

#[test]
fn driven_dimension_has_a_geometry_parameter_without_a_name_manager() {
    let result = dimension_doc(
        dim_body(1, 144, &[(200, 1), (200, 2)], 0.01, 466),
        true,
        vec![],
    );
    let parameter = &result.ir().design.parameters[0];
    assert!(matches!(parameter.definition, ParameterDefinition::Driven));
    assert!(
        matches!(parameter.value, Some(ParameterValue::Number(value)) if (value.get() - 10.0).abs() < 1e-9)
    );
    assert!(
        matches!(&result.ir().design.sketch_constraints[0].relation, SketchRelation::Distance { value: Dimension::Parameter(id), .. } if id == &parameter.id)
    );
    assert_checks(&result);
}

#[test]
fn angular_parameter_and_formula_keep_radians() {
    let result = dimension_doc(
        dim_body(3, 144, &[(200, 0), (201, 0)], FRAC_PI_2, 466),
        false,
        vec![(
            400,
            "Assoc subsystem Standard Relation implementation",
            sketch_formula(300, &[], "0E90"),
        )],
    );
    let parameter = &result.ir().design.parameters[0];
    assert_eq!(parameter.kind, Some(ValueKind::Quantity(Quantity::ANGLE)));
    assert!(
        matches!(parameter.value, Some(ParameterValue::Number(value)) if (value.get() - FRAC_PI_2).abs() < 1e-9)
    );
    assert!(
        matches!(&result.ir().design.sketch_constraints[0].relation, SketchRelation::Angle { value: Dimension::Parameter(id), .. } if id == &parameter.id)
    );
}

#[test]
fn formula_dimensions_promote_unnamed_dimension_inputs() {
    let result = dimension_doc(
        dim_body(1, 144, &[(200, 1), (200, 2)], 0.01, 466),
        false,
        vec![
            (
                301,
                "CLSID_JDim",
                dim_body(1, 144, &[(201, 1), (201, 2)], 0.01, 466),
            ),
            (
                400,
                "Assoc subsystem Standard Relation implementation",
                sketch_formula(300, &[301], "0E$1"),
            ),
        ],
    );
    assert_eq!(result.ir().design.parameters.len(), 2);
    let output = result
        .ir()
        .design
        .parameters
        .iter()
        .find(|parameter| {
            parameter.id
                == cadmpeg_ir::design::ids::ParameterId::compose(
                    &cadmpeg_ir::identity_namespace!("solidedge", "design", "parameter"),
                    300_u32,
                )
        })
        .unwrap();
    assert!(matches!(
        output.definition,
        ParameterDefinition::Expression(cadmpeg_ir::design::expr::Expression::Neutral(_))
    ));
    for constraint in &result.ir().design.sketch_constraints {
        assert!(matches!(
            constraint.relation,
            SketchRelation::Distance {
                value: Dimension::Parameter(_),
                ..
            }
        ));
    }
    assert_checks(&result);
}

#[test]
fn a_dimension_alias_uses_the_existing_parameter_and_refuses_mismatched_values() {
    for input_length in [0.01_f64, 0.02] {
        let result = dimension_doc(
            dim_body(1, 144, &[(200, 1), (200, 2)], 0.01, 466),
            false,
            vec![
                (202, "CLSID_JLine2d", line_body(0.0, 0.0, 0.0, input_length)),
                (
                    301,
                    "CLSID_JDim",
                    dim_body(1, 144, &[(202, 1), (202, 2)], input_length, 466),
                ),
                (400, "Name Manager object", sketch_names(&[(301, "height")])),
                (
                    401,
                    "Assoc subsystem Standard Relation implementation",
                    sketch_formula(300, &[301], "0E$1"),
                ),
            ],
        );
        let ir = result.ir();
        assert_eq!(ir.design.parameters.len(), 1);
        let constraint = ir
            .design
            .sketch_constraints
            .iter()
            .find(|constraint| constraint.id == crate::sketches::constraint_id(101, 300))
            .unwrap();
        let SketchRelation::Distance { value, .. } = &constraint.relation else {
            panic!()
        };
        if input_length == 0.01 {
            assert!(matches!(value, Dimension::Parameter(id) if id == &ir.design.parameters[0].id));
            assert!(!charges(
                &result,
                SolidEdgeLossCode::ParameterExpressionUnread
            ));
        } else {
            assert!(
                matches!(value, Dimension::Literal(length) if (length.get() - 10.0).abs() < 1e-9)
            );
            assert!(charges(
                &result,
                SolidEdgeLossCode::ParameterExpressionUnread
            ));
        }
        assert_checks(&result);
    }
}

#[test]
fn unread_formula_inputs_keep_the_measured_value_and_charge_the_sketch_loss() {
    for formula in [
        sketch_formula(300, &[999], "0E$1"),
        {
            let mut formula = sketch_formula(300, &[], "0E10");
            formula.pop();
            formula
        },
        sketch_formula(300, &[999], "0M$1"),
    ] {
        let result = dimension_doc(
            dim_body(1, 144, &[(200, 1), (200, 2)], 0.01, 466),
            false,
            vec![(
                400,
                "Assoc subsystem Standard Relation implementation",
                formula,
            )],
        );
        assert!(charges(
            &result,
            SolidEdgeLossCode::SketchDimensionFormulaUnread
        ));
        if let Some(parameter) = result.ir().design.parameters.first() {
            assert!(
                matches!(parameter.value, Some(ParameterValue::Number(value)) if (value.get() - 10.0).abs() < 1e-9)
            );
        }
    }
}

#[test]
fn formulas_of_another_quantity_stay_native_and_charge_the_sketch_loss() {
    for (inputs, text) in [
        (vec![], "0E10"),
        (vec![301], "0E$1+1"),
        (vec![301], "0E$1*$1"),
    ] {
        let result = dimension_doc(
            dim_body(1, 144, &[(200, 1), (200, 2)], 0.01, 466),
            false,
            vec![
                (
                    301,
                    "CLSID_JDim",
                    dim_body(1, 144, &[(201, 1), (201, 2)], 0.01, 466),
                ),
                (
                    400,
                    "Assoc subsystem Standard Relation implementation",
                    sketch_formula(300, &inputs, text),
                ),
            ],
        );
        assert!(charges(
            &result,
            SolidEdgeLossCode::SketchDimensionFormulaUnread
        ));
        let id = cadmpeg_ir::design::ids::ParameterId::compose(
            &cadmpeg_ir::identity_namespace!("solidedge", "design", "parameter"),
            300_u32,
        );
        let output = result
            .ir()
            .design
            .parameters
            .iter()
            .find(|parameter| parameter.id == id)
            .unwrap();
        assert!(matches!(
            output.definition,
            ParameterDefinition::Expression(cadmpeg_ir::design::expr::Expression::Source { .. })
        ));
        assert!(
            matches!(output.value, Some(ParameterValue::Number(value)) if (value.get() - 10.0).abs() < 1e-9)
        );
        assert_checks(&result);
    }
}

#[test]
fn additional_operand_layouts_keep_lengths_and_charge_only_unknown_state() {
    for (base, width) in [(112, 38), (92, 30), (88, 22)] {
        let mut dimension = vec![0; 250 - 8];
        dimension[0] = 1;
        dimension[15 - 8] = 1;
        put_u32(&mut dimension, base, 1);
        put_u32(&mut dimension, base + 4, 200);
        put_f64(&mut dimension, base + 20 + width, 0.01);
        let result = dimension_doc(dimension, false, vec![]);
        assert!(!charges(&result, SolidEdgeLossCode::SketchRelationsUnread));
        assert_eq!(
            charges(&result, SolidEdgeLossCode::SketchDimensionDrivingAssumed),
            width != 38
        );
        assert!(
            matches!(&result.ir().design.sketch_constraints[0].relation, SketchRelation::Distance { value: Dimension::Literal(value), .. } if (value.get() - 10.0).abs() < 1e-9)
        );
    }
}

#[test]
fn dimension_refusals_keep_curves_and_structured_losses() {
    let mut unsupported_selector = dim_body(1, 144, &[(200, 128), (201, 128)], 0.01, 466);
    unsupported_selector[11 - 8] = 1;
    for (dimension, code) in [
        (
            dim_body(1, 144, &[(999, 1)], 0.01, 466),
            SolidEdgeLossCode::SketchRelationsUnread,
        ),
        (
            dim_body(9, 144, &[(200, 0)], 0.01, 466),
            SolidEdgeLossCode::SketchRelationsUnread,
        ),
        (
            unsupported_selector,
            SolidEdgeLossCode::SketchRelationsUnread,
        ),
        (
            dim_body(3, 144, &[(200, 0)], FRAC_PI_2, 466),
            SolidEdgeLossCode::SketchRelationsUnread,
        ),
        (
            dim_body(3, 144, &[(200, 0), (200, 0)], FRAC_PI_2, 466),
            SolidEdgeLossCode::SketchRelationsUnread,
        ),
        (
            dim_body(1, 144, &[(200, 0)], 0.02, 466),
            SolidEdgeLossCode::SketchRelationDisagrees,
        ),
        (
            dim_body(3, 144, &[(200, 0), (201, 0)], 0.25, 466),
            SolidEdgeLossCode::SketchRelationDisagrees,
        ),
        (
            dim_body(2, 144, &[(200, 0)], 0.01, 466),
            SolidEdgeLossCode::SketchRelationsUnread,
        ),
        (
            {
                let mut value = dim_body(1, 144, &[(200, 0)], 0.01, 466);
                value.truncate(144 - 8);
                value
            },
            SolidEdgeLossCode::SketchRelationsUnread,
        ),
        (
            dim_body(1, 144, &[(200, 0)], f64::NAN, 466),
            SolidEdgeLossCode::SketchRelationsUnread,
        ),
    ] {
        let result = dimension_doc(dimension, false, vec![]);
        assert!(charges(&result, code));
        assert!(result.ir().design.sketch_constraints.is_empty());
        assert_eq!(result.ir().design.sketch_entities.len(), 2);
    }
}

#[test]
fn driven_full_diameter_keeps_its_measured_value() {
    let mut diameter = dim_body(5, 144, &[(202, 0)], 0.01, 443);
    diameter[15 - 8] = 0;
    let result = decode(build_doc(
        &[202, 300],
        vec![
            (202, "CLSID_JCircle2d", circle_body(0.0, 0.0, 0.005)),
            (300, "CLSID_JDim", diameter),
        ],
    ));
    assert!(!charges(
        &result,
        SolidEdgeLossCode::SketchRelationDisagrees
    ));
    let parameter = &result.ir().design.parameters[0];
    assert!(matches!(parameter.definition, ParameterDefinition::Driven));
    assert!(
        matches!(parameter.value, Some(ParameterValue::Number(value)) if (value.get() - 10.0).abs() < 1e-9)
    );
    assert_checks(&result);
}

#[test]
fn point_fix_reads_line_ends_and_refuses_other_indices() {
    for (selector, expected) in [
        (0, Some(DefiningRole::Start)),
        (1, Some(DefiningRole::End)),
        (2, None),
        (4, None),
    ] {
        let mut fix = vec![0; 30 - 8];
        put_u32(&mut fix, 8, 200);
        fix[12 - 8..].copy_from_slice(&[
            0xff, 0xff, 0xff, 0xff, 0, 0, 0, 0, 0, 0, 0xff, 0xff, 0xff, 0xff, 0, 0x40, 0, 0,
        ]);
        put_u32(&mut fix, 12, selector);
        let result = decode(build_doc(
            &[200, 300],
            vec![
                (200, "CLSID_JLine2d", line_body(0.0, 0.0, 0.01, 0.0)),
                (300, "CLSID_JFix2d", fix),
            ],
        ));
        if let Some(role) = expected {
            let SketchRelation::Fixed {
                of: Operand::Entity(id),
            } = &result.ir().design.sketch_constraints[0].relation
            else {
                panic!()
            };
            let point = result
                .ir()
                .design
                .sketch_entities
                .iter()
                .find(|entity| &entity.id == id)
                .unwrap();
            assert_eq!(point.roles[0].role, role);
        } else {
            assert!(charges(&result, SolidEdgeLossCode::SketchRelationsUnread));
            assert!(result.ir().design.sketch_constraints.is_empty());
        }
    }
}

#[test]
fn construction_curve_keypoints_keep_the_role_and_bound_no_region() {
    let rectangle = vec![
        (200, "CLSID_JLine2d", line_body(0.0, 0.0, 0.01, 0.0)),
        (201, "CLSID_JLine2d", line_body(0.01, 0.0, 0.01, 0.01)),
        (202, "CLSID_JLine2d", line_body(0.01, 0.01, 0.0, 0.01)),
        (203, "CLSID_JLine2d", line_body(0.0, 0.01, 0.0, 0.0)),
    ];
    let baseline = decode(build_doc(&[200, 201, 202, 203], rectangle.clone()));
    let faces = |result: &DecodeResult| {
        let arrangement = cadmpeg_ir::design::regions::Arrangement::new(
            &result.ir().design.sketch_entities,
            &result.ir().design.sketches[0].id,
        )
        .unwrap();
        arrangement.faces().unwrap().faces().len()
    };
    assert_eq!(faces(&baseline), 1);
    for flag in [0x8000_0016_u32, 0x8000_0018_u32] {
        let mut line = line_body(0.005, -0.005, 0.005, 0.015);
        line.extend(flag.to_le_bytes());
        let mut objects = rectangle.clone();
        objects.extend([
            (204, "CLSID_JLine2d", line),
            (
                300,
                "CLSID_JDim",
                dim_body(1, 144, &[(204, 1), (204, 2)], 0.02, 466),
            ),
        ]);
        let result = decode(build_doc(&[200, 201, 202, 203, 204, 300], objects));
        assert_eq!(faces(&result), 1);
        let points: Vec<_> = result
            .ir()
            .design
            .sketch_entities
            .iter()
            .filter(|entity| {
                entity
                    .roles
                    .iter()
                    .any(|role| role.of.as_str().ends_with("#204"))
            })
            .collect();
        assert_eq!(points.len(), 2);
        assert!(points.iter().all(|point| point.construction == Some(true)));
        assert_eq!(faces(&baseline), 1);
    }
}

#[test]
fn legacy_reference_line_dimension_checks_the_reference_and_measured_distance() {
    for (reference, value, orientation, loss) in [
        (200, 0.01, 0, None),
        (999, 0.01, 0, Some(SolidEdgeLossCode::SketchRelationsUnread)),
        (
            200,
            0.02,
            0,
            Some(SolidEdgeLossCode::SketchRelationDisagrees),
        ),
        (
            200,
            0.01,
            0x80,
            Some(SolidEdgeLossCode::SketchRelationsUnread),
        ),
    ] {
        let mut dimension = vec![0; 300 - 8];
        dimension[0] = 1;
        dimension[11 - 8] = orientation;
        dimension[15 - 8] = 1;
        put_u32(&mut dimension, 112, 2);
        put_u32(&mut dimension, 116, 200);
        put_u32(&mut dimension, 154, 201);
        put_u32(&mut dimension, 200, reference);
        put_f64(&mut dimension, 208, value);
        let result = decode(build_doc(
            &[200, 201, 300],
            vec![
                (200, "CLSID_JLine2d", line_body(0.0, 0.0, 0.01, 0.0)),
                (201, "CLSID_JLine2d", line_body(0.01, 0.01, 0.02, 0.01)),
                (300, "CLSID_JDim", dimension),
            ],
        ));
        if let Some(loss) = loss {
            assert!(charges(&result, loss));
            assert!(result.ir().design.sketch_constraints.is_empty());
        } else {
            assert!(matches!(&result.ir().design.sketch_constraints[0].relation,
                SketchRelation::Distance { a: Operand::Entity(id), value: Dimension::Literal(value), .. }
                if id.as_str().ends_with("#200") && (value.get() - 10.0).abs() < 1e-9));
        }
    }
}

#[test]
fn shorter_two_operand_dimensions_refuse_unread_point_selectors() {
    for (base, width) in [(92, 30), (88, 22)] {
        let mut dimension = vec![0; 250 - 8];
        dimension[0] = 1;
        put_u32(&mut dimension, base, 2);
        put_u32(&mut dimension, base + 4, 200);
        put_u32(&mut dimension, base + 4 + width, 201);
        put_f64(&mut dimension, base + 20 + 2 * width, 0.01);
        let result = dimension_doc(dimension, false, vec![]);
        assert!(charges(&result, SolidEdgeLossCode::SketchRelationsUnread));
        assert!(result.ir().design.sketch_constraints.is_empty());
    }
}

#[test]
fn driven_diameter_uses_measurement_when_the_trailing_set_value_is_zero() {
    for (kind, measured) in [(4, 0.005), (5, 0.01)] {
        let mut dimension = dim_body(kind, 144, &[(202, 0)], measured, 443);
        dimension[15 - 8] = 0;
        dimension.extend(0.0_f64.to_le_bytes());
        dimension.extend([1, 0, 1, 0]);
        dimension.extend(2_u32.to_le_bytes());
        dimension.resize(dimension.len() + 52, 0);
        let result = decode(build_doc(
            &[202, 300],
            vec![
                (202, "CLSID_JCircle2d", circle_body(0.0, 0.0, 0.005)),
                (300, "CLSID_JDim", dimension),
            ],
        ));
        assert!(!charges(&result, SolidEdgeLossCode::SketchRelationsUnread));
        assert!(!charges(
            &result,
            SolidEdgeLossCode::SketchRelationDisagrees
        ));
        let parameter = &result.ir().design.parameters[0];
        assert!(matches!(parameter.definition, ParameterDefinition::Driven));
        assert!(
            matches!(parameter.value, Some(ParameterValue::Number(value))
            if (value.get() - 10.0).abs() < 1e-9)
        );
    }
}

#[test]
fn driving_zero_set_values_and_negative_set_values_keep_the_refusal() {
    for (driving, set_value) in [(true, 0.0_f64), (true, -0.01), (false, -0.01)] {
        let mut dimension = dim_body(5, 144, &[(202, 0)], 0.005, 443);
        dimension[15 - 8] = u8::from(driving);
        dimension.extend(set_value.to_le_bytes());
        dimension.extend([1, 0, 1, 0]);
        dimension.extend(2_u32.to_le_bytes());
        dimension.resize(dimension.len() + 52, 0);
        let result = decode(build_doc(
            &[202, 300],
            vec![
                (202, "CLSID_JCircle2d", circle_body(0.0, 0.0, 0.005)),
                (300, "CLSID_JDim", dimension),
            ],
        ));
        assert!(charges(&result, SolidEdgeLossCode::SketchRelationsUnread));
        assert!(result.ir().design.sketch_constraints.is_empty());
    }
}

#[test]
fn current_operand_layouts_keep_both_keypoint_selectors() {
    for base in [144, 140, 136, 124, 120, 104] {
        let mut dimension = dim_body(1, base, &[(200, 2), (201, 2)], 0.01_f64.hypot(0.01), 466);
        dimension[11 - 8] = 1;
        let result = dimension_doc(dimension, false, vec![]);
        assert!(!charges(&result, SolidEdgeLossCode::SketchRelationsUnread));
        assert!(!charges(
            &result,
            SolidEdgeLossCode::SketchRelationDisagrees
        ));
        assert!(!charges(
            &result,
            SolidEdgeLossCode::SketchDimensionDrivingAssumed
        ));
        assert_eq!(result.ir().design.sketch_constraints.len(), 1);
        let SketchRelation::Distance {
            a: Operand::Entity(a),
            b: Operand::Entity(b),
            along: Some(cadmpeg_ir::design::ops::sketch::DistanceAxis::Aligned),
            value: Dimension::Literal(value),
            ..
        } = &result.ir().design.sketch_constraints[0].relation
        else {
            panic!()
        };
        assert!((value.get() - 10.0_f64.hypot(10.0)).abs() < 1e-9);
        for (id, member) in [(a, 200_u32), (b, 201)] {
            let entity = result
                .ir()
                .design
                .sketch_entities
                .iter()
                .find(|entity| &entity.id == id)
                .unwrap();
            assert_eq!(entity.roles.len(), 1);
            assert_eq!(entity.roles[0].role, DefiningRole::End);
            assert!(entity.roles[0].of.as_str().ends_with(&format!("#{member}")));
        }
        assert_checks(&result);
    }
}

#[test]
fn dimension_keypoints_keep_the_region_of_a_profile_without_construction_curves() {
    let rectangle = vec![
        (200, "CLSID_JLine2d", line_body(0.0, 0.0, 0.01, 0.0)),
        (201, "CLSID_JLine2d", line_body(0.01, 0.0, 0.01, 0.01)),
        (202, "CLSID_JLine2d", line_body(0.01, 0.01, 0.0, 0.01)),
        (203, "CLSID_JLine2d", line_body(0.0, 0.01, 0.0, 0.0)),
    ];
    let baseline = decode(build_doc(&[200, 201, 202, 203], rectangle.clone()));
    let mut objects = rectangle;
    objects.extend([
        (
            300,
            "CLSID_JDim",
            dim_body(1, 144, &[(200, 1), (200, 2)], 0.01, 466),
        ),
        (400, "Name Manager object", sketch_names(&[(300, "width")])),
    ]);
    let dimensioned = decode(build_doc(&[200, 201, 202, 203, 300], objects));
    assert_eq!(dimensioned.ir().design.sketch_constraints.len(), 1);
    for result in [&baseline, &dimensioned] {
        let design = &result.ir().design;
        assert!(design
            .sketch_entities
            .iter()
            .all(|entity| entity.construction != Some(true)));
        let arrangement = cadmpeg_ir::design::regions::Arrangement::new(
            &design.sketch_entities,
            &design.sketches[0].id,
        )
        .unwrap();
        assert_eq!(arrangement.faces().unwrap().faces().len(), 1);
        assert_checks(result);
    }
}

#[test]
fn counted_dimension_operands_refuse_truncated_rows_and_excessive_counts() {
    for (base, width) in [
        (144, 38),
        (140, 38),
        (136, 38),
        (124, 38),
        (120, 38),
        (104, 38),
        (112, 38),
        (92, 30),
        (88, 22),
    ] {
        for count in [1, u32::MAX] {
            let mut dimension = vec![0; base + 4 + width - 1 - 8];
            dimension[0] = 1;
            put_u32(&mut dimension, base, count);
            put_u32(&mut dimension, base + 4, 200);
            let result = dimension_doc(dimension, false, vec![]);
            assert!(charges(&result, SolidEdgeLossCode::SketchRelationsUnread));
            assert!(result.ir().design.sketch_constraints.is_empty());
            assert_eq!(result.ir().design.sketch_entities.len(), 2);
        }
    }
}
