// SPDX-License-Identifier: Apache-2.0
//! Semantic writer tests.

use crate::test_support::assert_edit_declined;
use crate::test_support::write_with_dimension;
use cadmpeg_core::serde_erase::json;

use crate::test_support::container::make_block;
use crate::test_support::container::sldprt_with_body;
use crate::test_support::decode_bytes;
use crate::test_support::design::parameter;
use crate::test_support::history::resolved_features_payload;
use crate::test_support::history::sldprt_with_body_and_history;
use crate::test_support::history::sldprt_with_body_and_resolved_features;
use crate::test_support::history::sldprt_with_keywords;
use crate::test_support::history::with_history;
use crate::test_support::native::sldprt_native;
use crate::test_support::native::update_sldprt_native;
use crate::test_support::parasolid::triangle_body;
use crate::test_support::pmi::pmi_semantic_payload_record;

const EPS_VALUE: f64 = 1.0e-12;

fn decoded_object_names(payload: &[u8], parent: &str) -> Vec<crate::records::FeatureInputName> {
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let policy = cadmpeg_core::decode::DecodePolicy::service();
    let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(payload, &arena, &policy)
        .expect("test context");
    crate::resolved_features::names::object_names(&ctx, payload, parent)
        .expect("compute the object names")
}

#[test]
fn decode_reads_pattern_count_pmi() {
    use cadmpeg_ir::design::parameter::ParameterValue;
    let mut source = with_history(sldprt_with_body(&triangle_body()), br#"<Keywords><Feature Name="MatrizL1" Type="MatrizL" id="132"><Dimension Name="D1">15</Dimension><Dimension Name="D3">2.54</Dimension></Feature></Keywords>"#, &[("moLPattern_c", "MatrizL1", 132)]);
    source.extend(make_block(
        0x0021_0049,
        "Contents/PMISemanticDataDB",
        &pmi_semantic_payload_record(
            "D1@MatrizL1",
            "01234567-89ab-cdef-0123-456789abcdef",
            "",
            15.0,
            "<DIM>",
        ),
    ));
    source.extend(make_block(
        0x0021_004a,
        "Contents/PMISemanticDataDB",
        &pmi_semantic_payload_record(
            "D2@MatrizL1",
            "fedcba98-7654-3210-fedc-ba9876543210",
            "",
            1.0,
            "<DIM>",
        ),
    ));

    let pmi_dates: Vec<_> = crate::test_support::container::scan(&source)
        .blocks
        .iter()
        .filter(|block| block.section.name() == Some("Contents/PMISemanticDataDB"))
        .map(|block| block.type_id)
        .collect();
    assert_eq!(pmi_dates, [0x0021_0049, 0x0021_004a]);

    let decoded = decode_bytes(crate::test_support::container::native_envelope_fixture(
        &source,
    ));
    let ir = decoded.ir();
    assert_eq!(parameter(ir, "D1").value, Some(ParameterValue::Integer(15)));
    assert_eq!(parameter(ir, "D2").value, Some(ParameterValue::Integer(1)));
    let native = sldprt_native(ir);
    for (name, value) in [("D1@MatrizL1", 15.0), ("D2@MatrizL1", 1.0)] {
        assert!(native
            .pmi_dimensions
            .iter()
            .any(|record| record.cad_text == name && record.value.get() == value));
    }
}

#[test]
fn semantic_writer_applies_design_edits_beside_geometry_edits() {
    let decoded = decode_bytes(crate::test_support::container::native_envelope_fixture(
        &sldprt_with_body_and_history(&triangle_body()),
    ));
    let mut decoded = cadmpeg_test_support::EditableDecodeResult::from(decoded);
    {
        let mut ir_edit = decoded.ir_mut();
        let moved = ir_edit.geometry.points[0].position().get();
        ir_edit.geometry.points[0].set_position(
            cadmpeg_ir::units::FinitePoint3::new(cadmpeg_ir::math::Point3::new(
                moved.x,
                moved.y,
                moved.z + 1.0,
            ))
            .expect("a finite position is a point"),
        );
    }

    let regenerated = write_with_dimension(&mut decoded, "Depth", 18.0);

    assert_eq!(
        sldprt_native(regenerated.ir()).feature_histories[0].features[0].parameters["Depth"],
        "18mm"
    );
    assert!(
        matches!(parameter(regenerated.ir(), "Depth").value, Some(cadmpeg_ir::design::parameter::ParameterValue::Number(value)) if (value.get() - 18.0).abs() < EPS_VALUE)
    );
}

#[test]
fn semantic_writer_patches_resolved_feature_sketch_types() {
    use crate::records::{FeatureInputClassRole, SketchInputKind};

    assert_eq!(
        serde_json::from_str::<SketchInputKind>(r#""curve""#).unwrap(),
        SketchInputKind::LineOrCircle
    );
    assert_eq!(
        json::to_string(&SketchInputKind::LineOrCircle).unwrap(),
        r#""line_or_circle""#
    );

    let source = sldprt_with_body_and_resolved_features(&triangle_body(), &[0, 1, 2, 3, 9]);
    let decoded = decode_bytes(source);
    let mut decoded = cadmpeg_test_support::EditableDecodeResult::from(decoded);
    let native = sldprt_native(decoded.ir());
    assert_eq!(native.feature_input_lanes.len(), 1);
    let lane = &native.feature_input_lanes[0];
    assert_eq!(lane.configuration.as_deref(), Some("0"));
    assert_eq!(
        lane.classes
            .iter()
            .map(|class| class.name.as_str())
            .collect::<Vec<_>>(),
        [
            "sgPointHandle",
            "sgLineHandle",
            "sgArcHandle",
            "sgPntPntDist"
        ]
    );
    assert!(lane.classes[..3]
        .iter()
        .all(|class| class.role() == FeatureInputClassRole::SketchEntity));
    assert_eq!(
        lane.classes[3].role(),
        FeatureInputClassRole::SketchConstraint
    );
    assert_eq!(
        lane.names
            .iter()
            .map(|name| name.value.as_str())
            .collect::<Vec<_>>(),
        ["Sketch1", "Boss-Extrude1", "D1"]
    );
    assert_eq!(lane.scalars.len(), 1);
    assert_eq!(lane.scalars[0].name, lane.names[2].id);
    assert_eq!(lane.scalars[0].value.unwrap().get(), 0.025);
    assert_eq!(lane.scalars[0].object_id, Some(1));
    assert_eq!(lane.scalars[0].entity_indices(), [0, 2]);
    assert_eq!(lane.references.len(), 2);
    assert_eq!(lane.references[0].object_index, 0);
    assert_eq!(lane.references[1].object_index, 2);
    assert!(lane
        .references
        .iter()
        .all(|reference| reference.kind == crate::records::FeatureInputOperandKind::D6));
    assert_eq!(lane.scalars[0].operands.len(), 2);
    assert_eq!(lane.scalars[0].operands[0].entity_index, 0);
    assert_eq!(lane.scalars[0].operands[1].entity_index, 2);
    assert_eq!(
        lane.scalars[0].operands[0].reference_ref,
        lane.references[0].id
    );
    assert_eq!(
        lane.scalars[0].operands[1].reference_ref,
        lane.references[1].id
    );
    assert!(lane.scalars[0]
        .operands
        .iter()
        .all(|operand| operand.kind == crate::records::FeatureInputOperandKind::D6));
    assert_eq!(lane.relation_bindings.len(), 1);
    assert_eq!(
        lane.relation_bindings[0].family,
        crate::records::FeatureInputRelationFamily::PointPointDistance
    );
    assert_eq!(lane.relation_bindings[0].class_ref, lane.classes[3].id);
    assert_eq!(lane.relation_bindings[0].scalar_ref, lane.scalars[0].id);
    assert_eq!(lane.relation_bindings[0].feature_ref, None);
    assert_eq!(
        lane.scalars[0].role,
        crate::records::FeatureInputScalarRole::Driving
    );
    assert!(
        lane.classes
            .iter()
            .enumerate()
            .all(|(ordinal, class)| class.ordinal
                == u32::try_from(ordinal).expect("ordinal fits u32"))
    );
    assert!(lane
        .sketch_entities
        .windows(2)
        .all(|entities| entities[0].offset() < entities[1].offset()));
    assert!(lane
        .sketch_entities
        .iter()
        .enumerate()
        .all(|(ordinal, entity)| entity.ordinal()
            == u32::try_from(ordinal).expect("ordinal fits u32")));
    assert!(lane
        .sketch_entities
        .iter()
        .enumerate()
        .all(|(ordinal, entity)| entity.local_id()
            == Some(u32::try_from(ordinal).expect("ordinal fits u32") + 1)));
    assert!(lane
        .sketch_entities
        .iter()
        .enumerate()
        .all(
            |(ordinal, entity)| entity.state_value.map(cadmpeg_ir::scalar::FiniteReal::get)
                == Some(
                    cadmpeg_core::convert::f64_from_index(ordinal).expect("ordinal is exact") + 1.0
                )
        ));
    let by_ordinal = |ordinal| {
        lane.sketch_entities
            .iter()
            .find(|entity| entity.ordinal() == ordinal)
            .unwrap()
    };
    assert_eq!(by_ordinal(0).kind(), SketchInputKind::Point);
    assert_eq!(
        by_ordinal(1).kind(),
        SketchInputKind::Relation(crate::records::SketchRelationKind::Distance)
    );
    assert_eq!(
        by_ordinal(2).kind(),
        SketchInputKind::Relation(crate::records::SketchRelationKind::Angle)
    );
    assert_eq!(
        by_ordinal(3).kind(),
        SketchInputKind::Relation(crate::records::SketchRelationKind::Radius)
    );
    assert_eq!(
        by_ordinal(4).kind(),
        SketchInputKind::Relation(crate::records::SketchRelationKind::Coincident)
    );
    update_sldprt_native(&mut decoded.ir_mut(), |native| {
        let entity = native.feature_input_lanes[0]
            .sketch_entities
            .iter_mut()
            .find(|entity| entity.ordinal() == 1)
            .unwrap();
        entity.reclassify(SketchInputKind::from_native_code(5));
        entity.state_value = cadmpeg_ir::scalar::FiniteReal::new(12.5);
    });

    let mut encoded = Vec::new();
    crate::test_support::plan_fixture_write_with_native_envelope(
        decoded.ir(),
        decoded.source_fidelity(),
        &mut encoded,
    )
    .unwrap();
    let scan = crate::test_support::container::scan(&encoded);
    assert_eq!(
        scan.blocks
            .iter()
            .filter(|block| block.section.name() == Some("Contents/Config-0-ResolvedFeatures"))
            .count(),
        1
    );
    let regenerated = decode_bytes(encoded);
    let entity = &sldprt_native(regenerated.ir()).feature_input_lanes[0].sketch_entities[1];
    assert_eq!(
        entity.kind(),
        SketchInputKind::Relation(crate::records::SketchRelationKind::Vertical)
    );
    assert_eq!(
        entity.state_value.map(cadmpeg_ir::scalar::FiniteReal::get),
        Some(12.5)
    );
    assert_eq!(
        sldprt_native(regenerated.ir()).feature_input_lanes[0]
            .sketch_entities
            .iter()
            .find(|entity| entity.ordinal() == 1)
            .unwrap()
            .kind(),
        SketchInputKind::Relation(crate::records::SketchRelationKind::Vertical)
    );
}

#[test]
fn semantic_writer_patch_declines_edited_feature_input_class_index() {
    assert_edit_declined(
        sldprt_with_body_and_resolved_features(&triangle_body(), &[0]),
        |native| {
            native.feature_input_lanes[0].classes[0].name = "sgOtherHandle".into();
        },
        "class index does not match",
    );
}

#[test]
fn semantic_writer_refuses_a_feature_input_name_value_that_disagrees_with_its_payload() {
    let source = sldprt_with_body_and_resolved_features(&triangle_body(), &[0]);
    let decoded = decode_bytes(source);
    let native = sldprt_native(decoded.ir());
    let mut lane = native.feature_input_lanes[0].clone();
    lane.names[1].value = "Depth".into();

    let error = crate::writer::resolved_feature_payload(
        &lane,
        &native.feature_histories,
        &[],
        &[],
        &cadmpeg_core::decode::test_support::service_decode_context(),
        cadmpeg_ir::units::Tolerances::default().linear,
    )
    .unwrap_err();

    assert!(
        error
            .to_string()
            .contains("name value does not match its native payload"),
        "{error}"
    );
}

#[test]
fn semantic_writer_patch_declines_edited_feature_input_scalar_index() {
    assert_edit_declined(
        sldprt_with_body_and_resolved_features(&triangle_body(), &[0]),
        |native| {
            native.feature_input_lanes[0].scalars[0].value =
                Some(cadmpeg_ir::scalar::FiniteReal::new(0.050).expect("finite test scalar"));
        },
        "scalar index does not match",
    );
}

/// Sets `D1` to `millimetres` in a document of `keywords` and the lane payload
/// `lane`, then reads the value back from the model and from the lane scalar.
#[track_caller]
fn assert_d1_edit_reaches_the_lane(keywords: &[u8], lane: &[u8], millimetres: f64, metres: f64) {
    let mut source = sldprt_with_keywords(keywords);
    source.extend(make_block(0x45, "Contents/Config-0-ResolvedFeatures", lane));
    let decoded = decode_bytes(crate::test_support::container::native_envelope_fixture(
        &source,
    ));
    let mut decoded = cadmpeg_test_support::EditableDecodeResult::from(decoded);
    let regenerated = write_with_dimension(&mut decoded, "D1", millimetres);
    let parameter = parameter(regenerated.ir(), "D1");
    assert!(
        matches!(parameter.value, Some(cadmpeg_ir::design::parameter::ParameterValue::Number(value)) if (value.get() - millimetres).abs() < EPS_VALUE)
    );
    let native = sldprt_native(regenerated.ir());
    assert!(native
        .feature_input_lanes
        .iter()
        .flat_map(|lane| &lane.scalars)
        .any(|scalar| scalar.value.unwrap().get() == metres));
}

#[test]
fn semantic_writer_updates_linked_resolved_feature_scalar() {
    assert_d1_edit_reaches_the_lane(
        br#"<Keywords><Extrusion Name="Boss-Extrude1" Type="BossExtrude"/></Keywords>"#,
        &resolved_features_payload(&[0]),
        50.0,
        0.05,
    );
}

mod renames;
