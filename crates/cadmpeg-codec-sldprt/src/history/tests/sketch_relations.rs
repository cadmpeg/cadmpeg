// SPDX-License-Identifier: Apache-2.0
//! Native sketch-relation grouping and unit decode tests.

use cadmpeg_test_support::EditableDecodeResult;

use crate::records::operand_tag::NativeOperandTag;
use std::io::Cursor;

use cadmpeg_ir::codec::{Codec, DecodeOptions};

use crate::test_support::container::make_block;
use crate::test_support::history::sldprt_with_compact_relation_pair;
use crate::test_support::history::sldprt_with_nested_sketch_profile;
use crate::test_support::history::sldprt_with_tagged_compact_relation;
use crate::test_support::history::sldprt_with_tagged_compact_relation_names;
use crate::test_support::history::sldprt_with_tagged_compact_relation_scalar;
use crate::test_support::native::sldprt_native;
use crate::test_support::parasolid::triangle_body;
use crate::SldprtCodec;

const EPS_VALUE: f64 = 1.0e-12;

fn parameter<'a>(
    ir: &'a cadmpeg_ir::CadIr,
    name: &str,
) -> &'a cadmpeg_ir::design::parameter::DesignParameter {
    ir.design
        .parameters
        .iter()
        .find(|parameter| {
            parameter
                .name
                .as_ref()
                .is_some_and(|stored| stored.as_str() == name)
        })
        .unwrap()
}

fn assert_parameter_value(ir: &cadmpeg_ir::CadIr, name: &str, expected: f64) {
    use cadmpeg_ir::design::parameter::ParameterValue;
    let parameter = parameter(ir, name);
    assert!(
        matches!(parameter.value, Some(ParameterValue::Number(value)) if (value.get() - expected).abs() < EPS_VALUE),
        "{parameter:?}"
    );
    assert!(parameter.native_ref.is_some());
}

fn constraint<'a>(
    ir: &'a cadmpeg_ir::CadIr,
    record: &str,
) -> &'a cadmpeg_ir::design::ops::sketch::SketchConstraint<cadmpeg_ir::design::ops::sketch::Planar>
{
    ir.design
        .sketch_constraints
        .iter()
        .find(|constraint| {
            constraint
                .native_ref
                .as_ref()
                .map(cadmpeg_ir::ids::Identity::as_str)
                == Some(record)
        })
        .unwrap()
}

#[test]
fn decode_projects_owned_native_sketch_relation() {
    use cadmpeg_ir::design::{
        feature::FeatureOperation,
        ops::sketch::SketchRelation,
        parameter::{ParameterOwner, ParameterValue},
    };

    let mut source = sldprt_with_nested_sketch_profile(&triangle_body());
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        br#"<Keywords><Sketch Name="Sketch1" Type="ProfileFeature"/></Keywords>"#,
    ));

    let decoded = EditableDecodeResult::from(
        SldprtCodec
            .decode(&mut Cursor::new(source), &DecodeOptions::default())
            .unwrap(),
    );
    let ir = decoded.ir();
    let feature = ir
        .design
        .features
        .iter()
        .find(|feature| feature.name.as_deref() == Some("Sketch1"))
        .expect("sketch feature");
    let FeatureOperation::Sketch(sketch) = &feature.definition.operation else {
        panic!("bound sketch feature")
    };
    let native = sldprt_native(ir);
    let lane = &native.feature_input_lanes[0];
    assert!(lane
        .sketch_entities
        .iter()
        .all(|entity| entity.feature_ref.as_deref()
            == feature
                .native_ref
                .as_ref()
                .map(cadmpeg_ir::ids::Identity::as_str)));
    let parameter = parameter(ir, "D1");
    assert_eq!(
        parameter.owner,
        Some(ParameterOwner::Feature(feature.id.clone()))
    );
    assert!(matches!(parameter.value, Some(ParameterValue::Number(value)) if value.get() == 25.0));
    let [relation] = lane.relation_instances.as_slice() else {
        panic!("one relation")
    };
    let constraint = constraint(ir, &relation.id);
    assert_eq!(&constraint.sketch, sketch);
    assert!(
        matches!(&constraint.relation, SketchRelation::Native { kind, .. } if kind.as_str() == "sldprt:sgPntPntDist")
    );
    assert_eq!(relation.operands.len(), 2);
    assert_eq!(relation.operands[0].entity_index, 0);
    assert_eq!(relation.operands[1].entity_index, 2);
    let findings = cadmpeg_ir::validate_neutral(decoded.ir(), Vec::new())
        .expect("validate the neutral model")
        .findings;
    assert!(findings.is_empty(), "{findings:#?}");
    crate::test_support::plan_inherited_write(
        decoded.ir(),
        decoded.source_fidelity(),
        &mut Vec::new(),
    )
    .unwrap();
}

#[test]
fn decode_groups_compact_relation_scalar_pair() {
    use cadmpeg_ir::design::ops::sketch::SketchRelation;

    let mut source = sldprt_with_compact_relation_pair(&triangle_body());
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        br#"<Keywords><Sketch Name="Sketch1" Type="ProfileFeature"/></Keywords>"#,
    ));
    let decoded = EditableDecodeResult::from(
        SldprtCodec
            .decode(&mut Cursor::new(source), &DecodeOptions::default())
            .unwrap(),
    );
    let native = sldprt_native(decoded.ir());
    let [relation] = native.feature_input_lanes[0].relation_instances.as_slice() else {
        panic!("one compact relation instance");
    };
    assert_eq!(relation.scalar_refs().len(), 2);
    let driving = native.feature_input_lanes[0]
        .scalars
        .iter()
        .find(|scalar| scalar.role == crate::records::FeatureInputScalarRole::Driving)
        .expect("driving scalar");
    let display = native.feature_input_lanes[0]
        .scalars
        .iter()
        .find(|scalar| scalar.role == crate::records::FeatureInputScalarRole::Display)
        .expect("display scalar");
    assert_eq!(relation.parameter_scalar_ref(), Some(driving.id.as_str()));
    assert_eq!(relation.display_scalar_ref(), Some(display.id.as_str()));
    assert_eq!(relation.operands.len(), 2);
    assert_eq!(relation.operands[0].entity_index, 0);
    assert_eq!(relation.operands[1].entity_index, 2);

    let constraint = constraint(decoded.ir(), &relation.id);
    assert!(
        matches!(&constraint.relation, SketchRelation::Native { kind, .. } if kind.as_str() == "sldprt:sgPntPntDist")
    );
    assert!(decoded
        .ir()
        .design
        .parameters
        .iter()
        .any(|parameter| parameter
            .native_ref
            .as_ref()
            .map(cadmpeg_ir::ids::Identity::as_str)
            == Some(driving.id.as_str())));
    crate::test_support::plan_inherited_write(
        decoded.ir(),
        decoded.source_fidelity(),
        &mut Vec::new(),
    )
    .unwrap();
}

#[test]
fn decode_starts_another_relation_after_two_repeated_operand_scalars() {
    let mut source = sldprt_with_tagged_compact_relation_names(
        &triangle_body(),
        "sgPntPntDist",
        [[0xd6, 0x80]; 2],
        &["Sketch1", "D1", "D2", "D3"],
    );
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        br#"<Keywords><Sketch Name="Sketch1" Type="ProfileFeature"/></Keywords>"#,
    ));
    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    let native = sldprt_native(decoded.ir());
    assert_eq!(native.feature_input_lanes[0].relation_instances.len(), 2);
    assert_eq!(
        native.feature_input_lanes[0]
            .relation_instances
            .iter()
            .map(|relation| relation.scalar_refs().len())
            .collect::<Vec<_>>(),
        vec![2, 1]
    );
}

#[test]
fn decode_groups_native_tagged_point_line_relations() {
    use cadmpeg_ir::design::ops::sketch::SketchRelation;

    let mut source = sldprt_with_tagged_compact_relation(
        &triangle_body(),
        "sgPntLineDist",
        [[0x7b, 0x83], [0x86, 0x83]],
    );
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        br#"<Keywords><Sketch Name="Sketch1" Type="ProfileFeature"/></Keywords>"#,
    ));
    let decoded = EditableDecodeResult::from(
        SldprtCodec
            .decode(&mut Cursor::new(source), &DecodeOptions::default())
            .unwrap(),
    );
    assert_parameter_value(decoded.ir(), "D2", 25.0);
    let native = sldprt_native(decoded.ir());
    let lane = &native.feature_input_lanes[0];
    assert_eq!(lane.references.len(), 4);
    assert!(lane
        .references
        .iter()
        .enumerate()
        .all(|(ordinal, reference)| {
            reference.kind
                == crate::records::FeatureInputOperandKind::Native(if ordinal % 2 == 0 {
                    NativeOperandTag::TAG_837B
                } else {
                    NativeOperandTag::TAG_8386
                })
        }));
    let [relation] = lane.relation_instances.as_slice() else {
        panic!("one point-line relation instance");
    };
    assert_eq!(
        relation.family,
        crate::records::FeatureInputRelationFamily::PointLineDistance
    );
    let constraint = constraint(decoded.ir(), &relation.id);
    assert!(
        matches!(&constraint.relation, SketchRelation::Native { kind, .. } if kind.as_str() == "sldprt:sgPntLineDist")
    );
    assert_eq!(
        relation.operands[0].kind,
        crate::records::FeatureInputOperandKind::Native(NativeOperandTag::TAG_837B)
    );
    assert_eq!(
        relation.operands[1].kind,
        crate::records::FeatureInputOperandKind::Native(NativeOperandTag::TAG_8386)
    );
    crate::test_support::plan_inherited_write(
        decoded.ir(),
        decoded.source_fidelity(),
        &mut Vec::new(),
    )
    .unwrap();
}

#[test]
fn decode_uses_relation_units_for_bare_integer_dimensions() {
    let mut source = sldprt_with_tagged_compact_relation(
        &triangle_body(),
        "sgPntPntVertDist",
        [[0xcb, 0x8d]; 2],
    );
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        br#"<Keywords><Sketch Name="Sketch1" Type="ProfileFeature"><Dimension Name="D2">25</Dimension></Sketch></Keywords>"#,
    ));
    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    assert_parameter_value(decoded.ir(), "D2", 25.0);
}

#[test]
fn decode_uses_relation_units_for_boolean_shaped_dimensions() {
    let mut source = sldprt_with_tagged_compact_relation_scalar(
        &triangle_body(),
        "sgPntPntDist",
        [[0xd6, 0x80]; 2],
        0.001,
    );
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        br#"<Keywords><Sketch Name="Sketch1" Type="ProfileFeature"><Dimension Name="D2">1</Dimension></Sketch></Keywords>"#,
    ));
    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    assert_parameter_value(decoded.ir(), "D2", 1.0);
}

#[test]
fn decode_uses_relation_units_for_bare_integer_angles() {
    let mut source =
        sldprt_with_tagged_compact_relation(&triangle_body(), "sgAnglDim", [[0xda, 0x8d]; 2]);
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        br#"<Keywords><Sketch Name="Sketch1" Type="ProfileFeature"><Dimension Name="D2">25</Dimension></Sketch></Keywords>"#,
    ));
    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    assert_parameter_value(decoded.ir(), "D2", 0.025);
}

#[test]
fn decode_groups_unary_circle_diameter_relations() {
    use cadmpeg_ir::design::ops::sketch::SketchRelation;

    let mut source = sldprt_with_tagged_compact_relation(
        &triangle_body(),
        "sgCircleDim",
        [[0xfe, 0x83], [0, 0]],
    );
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        br#"<Keywords><Sketch Name="Sketch1" Type="ProfileFeature"><Dimension Name="D2">&lt;MOD-DIAM&gt;25mm</Dimension></Sketch></Keywords>"#,
    ));
    let decoded = EditableDecodeResult::from(
        SldprtCodec
            .decode(&mut Cursor::new(source), &DecodeOptions::default())
            .unwrap(),
    );
    let native = sldprt_native(decoded.ir());
    let [relation] = native.feature_input_lanes[0].relation_instances.as_slice() else {
        panic!("one circle-diameter relation instance");
    };
    assert_eq!(
        relation.family,
        crate::records::FeatureInputRelationFamily::CircleDiameter
    );
    assert_eq!(relation.operands.len(), 1);
    assert_eq!(
        relation.operands[0].kind,
        crate::records::FeatureInputOperandKind::Native(NativeOperandTag::TAG_83FE)
    );
    let parameter = parameter(decoded.ir(), "D2");
    assert_eq!(
        relation.parameter_scalar_ref(),
        parameter
            .native_ref
            .as_ref()
            .map(cadmpeg_ir::ids::Identity::as_str)
    );
    let constraint = constraint(decoded.ir(), &relation.id);
    assert!(
        matches!(&constraint.relation, SketchRelation::Native { kind, .. } if kind.as_str() == "sldprt:sgCircleDim")
    );
    crate::test_support::plan_inherited_write(
        decoded.ir(),
        decoded.source_fidelity(),
        &mut Vec::new(),
    )
    .unwrap();
}

#[test]
fn decode_groups_each_circle_dimension_operand_tag() {
    for tag in [
        [0xcc, 0x80],
        [0xfe, 0x83],
        [0xb6, 0x8a],
        [0x9d, 0x92],
        [0x69, 0xbd],
        [0x46, 0x81],
    ] {
        let mut source =
            sldprt_with_tagged_compact_relation(&triangle_body(), "sgCircleDim", [tag, [0, 0]]);
        source.extend(make_block(
            0x42,
            "swXmlContents/KeyWords",
            br#"<Keywords><Sketch Name="Sketch1" Type="ProfileFeature"/></Keywords>"#,
        ));
        let decoded = SldprtCodec
            .decode(&mut Cursor::new(source), &DecodeOptions::default())
            .unwrap();
        let native = sldprt_native(decoded.ir());
        let [relation] = native.feature_input_lanes[0].relation_instances.as_slice() else {
            panic!("one circle-diameter relation for tag {tag:02x?}");
        };
        assert_eq!(
            relation.family,
            crate::records::FeatureInputRelationFamily::CircleDiameter
        );
        let [operand] = relation.operands.as_slice() else {
            panic!("one circle-diameter operand for tag {tag:02x?}");
        };
        assert_eq!(
            operand.kind,
            crate::records::FeatureInputOperandKind::Native(
                u16::from_le_bytes(tag).try_into().unwrap()
            )
        );
        assert_eq!(operand.entity_index, 0);
    }
}

#[test]
fn decode_uses_declaration_to_disambiguate_native_relation_tags() {
    let cases = [
        (
            "sgPntPntDist",
            [0x7b, 0x83],
            crate::records::FeatureInputRelationFamily::PointPointDistance,
        ),
        (
            "sgPntPntDist",
            [0xd5, 0x80],
            crate::records::FeatureInputRelationFamily::PointPointDistance,
        ),
        (
            "sgPntPntDist",
            [0x38, 0x81],
            crate::records::FeatureInputRelationFamily::PointPointDistance,
        ),
        (
            "sgPntPntDist",
            [0xac, 0x80],
            crate::records::FeatureInputRelationFamily::PointPointDistance,
        ),
        (
            "sgLLDist",
            [0x86, 0x83],
            crate::records::FeatureInputRelationFamily::LineLineDistance,
        ),
        (
            "sgLLDist",
            [0x0f, 0x81],
            crate::records::FeatureInputRelationFamily::LineLineDistance,
        ),
        (
            "sgPntPntDist",
            [0x7c, 0xbc],
            crate::records::FeatureInputRelationFamily::PointPointDistance,
        ),
        (
            "sgLLDist",
            [0x87, 0xbc],
            crate::records::FeatureInputRelationFamily::LineLineDistance,
        ),
        (
            "sgPntPntHorDist",
            [0xcb, 0x8d],
            crate::records::FeatureInputRelationFamily::PointPointHorizontalDistance,
        ),
        (
            "sgPntPntHorDist",
            [0xd5, 0x80],
            crate::records::FeatureInputRelationFamily::PointPointHorizontalDistance,
        ),
        (
            "sgPntPntVertDist",
            [0xcb, 0x8d],
            crate::records::FeatureInputRelationFamily::PointPointVerticalDistance,
        ),
        (
            "sgPntPntVertDist",
            [0xd5, 0x80],
            crate::records::FeatureInputRelationFamily::PointPointVerticalDistance,
        ),
        (
            "sgAnglDim",
            [0xda, 0x8d],
            crate::records::FeatureInputRelationFamily::Angle,
        ),
        (
            "sgAnglDim",
            [0xd5, 0x80],
            crate::records::FeatureInputRelationFamily::Angle,
        ),
    ];
    for (class, tag, family) in cases {
        let mut source = sldprt_with_tagged_compact_relation(&triangle_body(), class, [tag; 2]);
        source.extend(make_block(
            0x42,
            "swXmlContents/KeyWords",
            br#"<Keywords><Sketch Name="Sketch1" Type="ProfileFeature"/></Keywords>"#,
        ));
        let decoded = SldprtCodec
            .decode(&mut Cursor::new(source), &DecodeOptions::default())
            .unwrap();
        let expected = if family == crate::records::FeatureInputRelationFamily::Angle {
            0.025
        } else {
            25.0
        };
        assert_parameter_value(decoded.ir(), "D2", expected);
        let native = sldprt_native(decoded.ir());
        let [relation] = native.feature_input_lanes[0].relation_instances.as_slice() else {
            panic!("one native-tagged relation instance for {class}");
        };
        assert_eq!(relation.family, family);
        assert!(relation.operands.iter().all(|operand| operand.kind
            == crate::records::FeatureInputOperandKind::Native(
                u16::from_le_bytes(tag).try_into().unwrap()
            )));
        let projected = constraint(decoded.ir(), &relation.id);
        assert!(
            matches!(&projected.relation, cadmpeg_ir::design::ops::sketch::SketchRelation::Native { kind, .. } if kind.as_str() == format!("sldprt:{class}"))
        );
    }
}
