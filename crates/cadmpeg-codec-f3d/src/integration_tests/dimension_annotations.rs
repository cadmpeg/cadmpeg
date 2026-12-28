// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::codec::CodecBackend;
use serde_json::Value;

use super::{assert_valid, decode};
use crate::loss::F3dLossCode;
use crate::test_support::design_facts::{rows, wire};
use crate::test_support::native_fixture::f3d_native;
use crate::test_support::zip_fixture::{
    f3d_with_generated_sketch_annotation, f3d_with_generated_sketch_presentation,
    f3d_with_sketch_annotation_records, AnnotationRecord, SketchAnnotationCase,
};
use crate::F3dCodec;

fn point_entity(ir: &Value, native: &cadmpeg_f3d_native::native::F3dNative, index: u32) -> String {
    let source = native
        .sketch_points
        .iter()
        .find(|point| point.record_index == index)
        .unwrap();
    let entity = rows(&ir["design"]["sketch_entities"])
        .iter()
        .find(|entity| entity["native_ref"] == source.id.as_str())
        .unwrap();
    entity["id"].as_str().unwrap().to_owned()
}

fn horizontal_distance(constraint: &Value) -> Option<([Value; 2], Value)> {
    let relation = &constraint["relation"];
    let value = &relation["value"];
    (relation["kind"] == "distance" && value["along"]["kind"] == "horizontal").then(|| {
        (
            ["a", "b"].map(|end| {
                assert_eq!(value[end]["kind"], "entity", "{constraint}");
                value[end]["value"].clone()
            }),
            value["value"]["value"].clone(),
        )
    })
}

#[test]
fn dimension_annotation_empty_metadata_projects_the_governed_parameter_and_entities() {
    let result = decode(f3d_with_generated_sketch_annotation(
        SketchAnnotationCase::Valid,
    ));
    assert_valid(&result);
    let native = f3d_native(result.ir());
    assert_eq!(native.design_dimension_annotation_frames.len(), 1);
    let frame = &native.design_dimension_annotation_frames[0];
    assert_eq!(frame.entity_genesis(), None);
    assert_eq!(frame.companion_record_index, Some(1202));
    assert_eq!(frame.governing_companion_record_index, 1205);
    let source_parameter = native
        .design_parameters
        .iter()
        .find(|parameter| parameter.record_index == 1204)
        .unwrap();
    let expected_parameter = crate::record_ids::neutral_parameter_id(source_parameter);
    let ir = wire(result.ir());
    let constraints = rows(&ir["design"]["sketch_constraints"])
        .iter()
        .filter(|constraint| constraint["native_ref"] == frame.id.as_str())
        .collect::<Vec<_>>();
    let [constraint] = constraints.as_slice() else {
        panic!("one constraint of the frame: {constraints:?}");
    };
    let points = [1300, 1302].map(|index| point_entity(&ir, &native, index));
    assert_eq!(
        horizontal_distance(constraint).expect("horizontal dimension"),
        (
            points.map(Value::from),
            Value::from(expected_parameter.as_str())
        )
    );
    assert!(<F3dCodec as CodecBackend>::validate_native(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec),
        result.ir(),
        None
    )
    .unwrap()
    .iter()
    .all(|finding| finding.entity.as_deref() != Some(frame.id.as_str())));
    assert!(!result.report().losses.iter().any(|loss| loss.code
        == F3dLossCode::SketchDimensionNativeRetained
            .note(String::new())
            .code));
}

#[test]
fn a_dimension_of_a_sketch_scope_is_read_in_every_language() {
    let result = decode(f3d_with_generated_sketch_annotation(
        SketchAnnotationCase::LocalizedKind,
    ));
    assert_valid(&result);
    let native = f3d_native(result.ir());
    let dimension = native
        .design_parameters
        .iter()
        .find(|parameter| parameter.record_index == 1204)
        .unwrap();
    assert_eq!(dimension.source_kind(), "Lineare Skizzenmaß");
    assert_eq!(
        dimension.kind(),
        cadmpeg_f3d_native::records::parameters::DesignParameterKind::Dimension
    );
    let [frame] = native.design_dimension_annotation_frames.as_slice() else {
        panic!("one annotation frame of the localized dimension");
    };
    assert_eq!(frame.governing_companion_record_index, 1205);
    let assumed = F3dLossCode::ParameterRoleAssumed.kind();
    assert!(result
        .report()
        .losses
        .iter()
        .all(|loss| loss.code != assumed));
}

#[test]
fn dimension_annotation_empty_metadata_keeps_ambiguous_and_refused_dimensions_with_losses() {
    for case in [
        SketchAnnotationCase::Ambiguous,
        SketchAnnotationCase::UnknownOperand,
        SketchAnnotationCase::MetadataCount,
    ] {
        let result = decode(f3d_with_generated_sketch_annotation(case));
        let native = f3d_native(result.ir());
        assert_eq!(
            native.design_dimension_annotation_frames.len(),
            usize::from(case == SketchAnnotationCase::Ambiguous)
        );
        let source = native
            .design_parameters
            .iter()
            .find(|parameter| parameter.record_index == 1204)
            .unwrap();
        let expected_parameter = crate::record_ids::neutral_parameter_id(source);
        let ir = wire(result.ir());
        assert!(rows(&ir["design"]["sketch_constraints"])
            .iter()
            .filter(|constraint| constraint["relation"]["kind"] == "native")
            .flat_map(|constraint| rows(&constraint["relation"]["value"]["values"]))
            .any(|value| value["value"]["value"] == expected_parameter.as_str()));
        assert!(result.report().losses.iter().any(|loss| loss.code
            == F3dLossCode::SketchDimensionNativeRetained
                .note(String::new())
                .code));
    }
}

#[test]
fn records_after_a_position_without_references_are_kept_with_the_assumption_reported() {
    use AnnotationRecord::{Frame, Parameter, Position};
    let payload = F3dLossCode::ParameterCompanionPayloadAssumed;
    let interval = F3dLossCode::DimensionFrameIntervalAssumed;
    for (order, companion, expected) in [
        (&[Frame][..], Some(1202), None),
        (&[Position, Frame], Some(1202), Some(payload)),
        (&[Parameter, Frame], None, None),
        (&[Parameter, Position, Frame], None, Some(interval)),
        (&[Parameter, Frame, Position], None, None),
    ] {
        let result = decode(f3d_with_sketch_annotation_records(
            SketchAnnotationCase::Valid,
            1.0e-6,
            order,
        ));
        assert_valid(&result);
        let native = f3d_native(result.ir());
        let [frame] = native.design_dimension_annotation_frames.as_slice() else {
            panic!("one annotation frame");
        };
        assert_eq!(frame.companion_record_index, companion);
        assert_eq!(frame.governing_companion_record_index, 1205);
        assert_eq!(
            native
                .design_parameter_scopes
                .iter()
                .any(|scope| scope.record_index == 500),
            order.contains(&Position)
        );
        for code in [payload, interval] {
            let stated = result
                .report()
                .losses
                .iter()
                .filter(|loss| loss.code == code.kind() && loss.message.contains("DR-4471"))
                .count();
            assert_eq!(stated, usize::from(expected == Some(code)), "{code:?}");
        }
        if expected == Some(payload) {
            let companion = native
                .design_parameter_companions
                .iter()
                .find(|companion| companion.record_index() == 1202)
                .unwrap();
            let loss = result
                .report()
                .losses
                .iter()
                .find(|loss| loss.code == payload.kind())
                .unwrap();
            assert!(loss.message.contains(companion.id()));
        }
        let unplaced = F3dLossCode::FeaturePositionOrderAssumed.kind();
        assert_eq!(
            result
                .report()
                .losses
                .iter()
                .any(|loss| loss.code == unplaced),
            order.contains(&Position)
        );
    }
}

const PRESENTATION_V1: &str = "6CCF41D5-40BE-48ED-A834-18F3EAED6C57";
const PRESENTATION_V3: &str = "8C780195-72C0-4a56-A911-E43AB14357F2";
const PAIR_ENTITY_TRACKING: &str = "90055C05-546C-4EE7-B3C9-3DD922AD0C9C";
const PAIR_DIMENSION: &str = "855F0A64-6286-4FFC-B918-BC394F600107";

#[test]
fn presentation_frame_classes_resolve_through_type_table_ordinals() {
    for (primary, paired) in [
        (PRESENTATION_V3, PAIR_DIMENSION),
        (PRESENTATION_V3, PAIR_ENTITY_TRACKING),
        (PRESENTATION_V1, PAIR_DIMENSION),
    ] {
        let result = decode(f3d_with_generated_sketch_presentation(primary, paired));
        assert_valid(&result);
        let native = f3d_native(result.ir());
        let [frame] = native.design_dimension_presentation_frames.as_slice() else {
            panic!("one presentation frame for {primary} and {paired}")
        };
        assert_eq!(frame.class_tag.as_str(), "273");
        assert_eq!(frame.paired_class_tag.as_str(), "274");
        assert_eq!(frame.owner_reference, 277);
        assert_eq!(frame.governing_parameter_record_index, 1204);
        assert_eq!(frame.governing_companion_record_index, 1205);
        assert_eq!(
            frame
                .operands
                .iter()
                .map(|operand| (operand.geometry_record_index.get(), operand.role))
                .collect::<Vec<_>>(),
            [(1300, 0), (1302, 1)]
        );
        let source = native
            .design_parameters
            .iter()
            .find(|parameter| parameter.record_index == 1204)
            .unwrap();
        let expected_parameter = crate::record_ids::neutral_parameter_id(source);
        let ir = wire(result.ir());
        let expected = (
            [1300, 1302].map(|index| Value::from(point_entity(&ir, &native, index))),
            Value::from(expected_parameter.as_str()),
        );
        assert!(rows(&ir["design"]["sketch_constraints"])
            .iter()
            .filter_map(horizontal_distance)
            .any(|stated| stated == expected));
    }
}

#[test]
fn presentation_frame_requires_a_registered_primary_and_paired_type() {
    let unrelated = "00000000-0000-0000-0000-00000000ABCD";
    for (primary, paired) in [
        (PRESENTATION_V3, unrelated),
        (unrelated, PAIR_DIMENSION),
        (PAIR_DIMENSION, PRESENTATION_V3),
    ] {
        let result = decode(f3d_with_generated_sketch_presentation(primary, paired));
        assert!(f3d_native(result.ir())
            .design_dimension_presentation_frames
            .is_empty());
    }
}
