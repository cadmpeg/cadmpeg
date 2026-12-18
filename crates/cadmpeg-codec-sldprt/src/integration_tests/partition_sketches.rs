// SPDX-License-Identifier: Apache-2.0
//! Nested solid snapshots and sheet profiles use the same kernel header.

use super::{assert_valid, decode};
use crate::loss::SldprtLossCode;
use crate::test_support::container::{make_block, sldprt_with_body};
use crate::test_support::native::sldprt_native;
use crate::test_support::parasolid::{
    owned_triangle_with_kind, parasolid_with_body, tilted_triangle_body, triangle_body,
    triangle_sheet, Triangle,
};
use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_test_support::EditableDecodeResult;

#[test]
fn nested_solid_transmit_has_feature_input_solid_body_retained_loss() {
    let description = ": TRANSMIT FILE created by modeller version 2400000";
    let schema = "SCH_2400000_20000_13006";
    let solid = triangle_sheet(&[owned_triangle_with_kind(0, 700, 0.0, 1)]).stream_body();
    let sheet = triangle_sheet(&[owned_triangle_with_kind(0, 700, 0.0, 3)]).stream_body();
    let mut payload = parasolid_with_body("profile", "SCH_SW_33103_11000", &triangle_body());
    payload.extend(
        cadmpeg_parasolid::xt::encode::write_described_transmit_stream(
            &cadmpeg_ir::examples::unit_cube().unwrap(),
            &crate::writer::emitter_profile(
                cadmpeg_parasolid::xt::encode::SchemaDiscriminant::SchSw33103,
                0.001,
            ),
            description,
        )
        .unwrap(),
    );
    payload.extend(parasolid_with_body(
        description,
        "SCH_SW_33103_11000",
        &sheet,
    ));
    payload.extend(parasolid_with_body(description, schema, &sheet));
    for active_body in [solid.as_slice(), &[]] {
        let baseline = decode(sldprt_with_body(active_body));
        let mut bytes = sldprt_with_body(active_body);
        bytes.extend(make_block(
            0x45,
            "Contents/Config-0-ResolvedFeatures",
            &payload,
        ));
        let result = decode(bytes);
        let design = &result.ir().design;
        let geometry = &result.ir().geometry;
        assert_eq!(geometry.bodies, baseline.ir().geometry.bodies);
        assert_eq!(geometry.faces, baseline.ir().geometry.faces);
        assert_eq!(design.sketches.len(), 2);
        assert_eq!(
            design
                .sketch_entities
                .iter()
                .filter(|entity| matches!(
                    entity.definition,
                    cadmpeg_ir::design::ops::sketch::EntityDefinition::Free(
                        cadmpeg_ir::design::ops::sketch::PlanarCurve::Line { .. }
                    )
                ))
                .count(),
            6
        );
        assert!(design
            .features
            .iter()
            .any(|feature| feature.name.as_deref() == Some("profile")));
        assert!(design.sketches.iter().any(|sketch| design
            .features
            .iter()
            .any(|feature| feature.id == sketch.owner && feature.name.is_none())));
        assert!(design
            .features
            .iter()
            .all(|feature| feature.name.as_deref() != Some(description)));
        let retained = result
            .report()
            .losses
            .iter()
            .filter(|loss| loss.code == SldprtLossCode::FeatureInputSolidBodyRetained.kind())
            .count();
        assert_eq!(retained, 1);
        assert_eq!(
            SldprtLossCode::FeatureInputSolidBodyRetained
                .kind()
                .local_code(),
            "feature.input-solid-body-retained"
        );
        let support_retained = result
            .report()
            .losses
            .iter()
            .filter(|loss| loss.code == SldprtLossCode::FeatureInputSupportFaceRetained.kind())
            .count();
        assert_eq!(support_retained, 0);
        assert_eq!(
            SldprtLossCode::FeatureInputSupportFaceRetained
                .kind()
                .local_code(),
            "feature.input-support-face-retained"
        );
        let native = sldprt_native(result.ir());
        assert_eq!(native.feature_input_lanes.len(), 1);
        assert_eq!(
            native.feature_input_lanes[0].native_payload.as_slice(),
            payload
        );
        assert_valid(&result);
    }
}

/// A support-face snapshot whose face lies off the plane of the profile sketch
/// keeps its native form. The face is either parallel to that plane at another
/// offset or at an angle to it, so a comparison of the normals alone and one of
/// the offsets alone each reject both sheets.
#[test]
fn support_face_sheet_off_the_sketch_planes_is_retained() {
    let description = ": TRANSMIT FILE created by modeller version 2400000";
    let schema = "SCH_2400000_20000_13006";
    let parallel = triangle_sheet(&[Triangle::at(10, [0.0, 0.0, 10.0])]).stream_body();
    for sheet in [parallel, tilted_triangle_body()] {
        let mut payload = parasolid_with_body("profile", "SCH_SW_33103_11000", &triangle_body());
        payload.extend(parasolid_with_body(description, schema, &sheet));
        let mut bytes = sldprt_with_body(&triangle_body());
        bytes.extend(make_block(
            0x45,
            "Contents/Config-0-ResolvedFeatures",
            &payload,
        ));
        let result = decode(bytes);
        assert_eq!(
            result
                .report()
                .losses
                .iter()
                .filter(|loss| loss.code == SldprtLossCode::FeatureInputSupportFaceRetained.kind())
                .count(),
            1
        );
        assert_valid(&result);
    }
}

#[test]
fn stock_body_partition_retains_inputs_and_current_partition_membership() {
    let description = ": TRANSMIT FILE (partition) created by modeller version 2400000";
    let schema = "SCH_2400000_20000_13006";
    let current = triangle_sheet(&[owned_triangle_with_kind(0, 700, 0.0, 1)]).stream_body();
    let stock = triangle_sheet(&[owned_triangle_with_kind(0, 900, 10.0, 1)]).stream_body();
    let payload = parasolid_with_body(description, schema, &stock);
    for current_body in [current.as_slice(), &[]] {
        let baseline = decode(sldprt_with_body(current_body));
        let mut bytes = sldprt_with_body(current_body);
        bytes.extend(make_block(0x20, "Contents/Config-0-StockBodies", &payload));
        let result = decode(bytes.clone());
        assert_eq!(result.ir().geometry.bodies, baseline.ir().geometry.bodies);
        assert_eq!(result.ir().geometry.faces, baseline.ir().geometry.faces);
        assert_eq!(
            result.ir().design.configurations,
            baseline.ir().design.configurations
        );
        assert!(result
            .report()
            .losses
            .iter()
            .any(|loss| loss.code == SldprtLossCode::FeatureInputSolidBodyRetained.kind()));
        let retained = result
            .source_fidelity()
            .retained_record(crate::SOURCE_IMAGE_ID)
            .unwrap();
        assert_eq!(retained.data().unwrap(), bytes);
        assert_valid(&result);
    }
    let mut bytes = sldprt_with_body(&current);
    bytes.extend(make_block(0x20, "Contents/Config-1-Partition", &payload));
    let result = decode(bytes);
    assert_eq!(result.ir().geometry.bodies.len(), 2);
    assert_eq!(result.ir().geometry.faces.len(), 2);
    assert_valid(&result);
}

#[test]
fn geometry_depth_keeps_no_annotation_of_an_unstated_sketch() {
    let description = ": TRANSMIT FILE created by modeller version 2400000";
    let schema = "SCH_2400000_20000_13006";
    let sheet = triangle_sheet(&[owned_triangle_with_kind(0, 700, 0.0, 3)]).stream_body();
    let mut payload = parasolid_with_body("profile", "SCH_SW_33103_11000", &triangle_body());
    payload.extend(parasolid_with_body(
        description,
        "SCH_SW_33103_11000",
        &sheet,
    ));
    payload.extend(parasolid_with_body(description, schema, &sheet));
    let solid = triangle_sheet(&[owned_triangle_with_kind(0, 700, 0.0, 1)]).stream_body();
    let mut bytes = sldprt_with_body(&solid);
    bytes.extend(make_block(
        0x45,
        "Contents/Config-0-ResolvedFeatures",
        &payload,
    ));
    assert!(!decode(bytes.clone()).ir().design.sketches.is_empty());
    let options = DecodeOptions {
        demand: cadmpeg_core::decode::DecodeDepth::Geometry.into(),
        ..DecodeOptions::default()
    };
    let result = EditableDecodeResult::from(
        crate::SldprtCodec
            .decode(&mut std::io::Cursor::new(bytes), &options)
            .unwrap(),
    );
    assert!(result.ir().design.sketches.is_empty());
    assert!(result.ir().design.sketch_entities.is_empty());
    assert!(!result.ir().geometry.faces.is_empty());
    let validation =
        cadmpeg_ir::validate_neutral_with_source_fidelity(result.ir(), result.source_fidelity())
            .unwrap();
    assert!(validation.is_ok(), "{validation:#?}");
}

#[test]
fn an_assembly_keeps_no_annotation_of_a_sketch_that_it_does_not_state() {
    use crate::test_support::mirror::{assembly, configuration, tree};

    let mut payload = parasolid_with_body("profile", "SCH_SW_33103_11000", &triangle_body());
    let sheet = triangle_sheet(&[owned_triangle_with_kind(0, 700, 0.0, 3)]).stream_body();
    payload.extend(parasolid_with_body(
        ": TRANSMIT FILE created by modeller version 2400000",
        "SCH_2400000_20000_13006",
        &sheet,
    ));
    let source = assembly(
        &tree("8", "1 0 0 0 0 1 0 0 0 0 1 0 0 0 0 1"),
        &payload,
        &configuration(26, 25, 25),
    );
    let result = EditableDecodeResult::from(
        crate::SldprtCodec
            .decode(&mut std::io::Cursor::new(source), &DecodeOptions::default())
            .unwrap(),
    );
    assert!(result.ir().design.sketches.is_empty());
    let validation =
        cadmpeg_ir::validate_neutral_with_source_fidelity(result.ir(), result.source_fidelity())
            .unwrap();
    assert!(validation.is_ok(), "{validation:#?}");
}

#[test]
fn drawn_sketch_on_face_binds_marker_entities_instead_of_support_face() {
    use cadmpeg_ir::design::feature::FeatureOperation;
    use cadmpeg_ir::design::ops::sketch::{EntityDefinition, PlanarCurve};
    use cadmpeg_ir::design::selection::{PickTarget, Picks};

    let bytes = std::fs::read(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../corpus/sldprt/extrude_two_dir_through_all.SLDPRT"),
    )
    .unwrap();
    let result = decode(bytes);
    let design = &result.ir().design;

    // Both Sketch1 and Sketch2 bind their drawn `sketch#markers:` geometry;
    // the support-face sheet transmit in Sketch2 is not emitted as a sketch.
    assert_eq!(design.sketches.len(), 2);
    assert!(design
        .sketches
        .iter()
        .all(|sketch| sketch.id.as_str().contains("#markers:")));

    let boss2 = design
        .features
        .iter()
        .find(|feature| feature.name.as_deref() == Some("Boss-Extrude2"))
        .expect("Boss-Extrude2 present");
    let FeatureOperation::Extrude(extrude) = &boss2.definition.operation else {
        panic!("expected Extrude operation");
    };
    let Picks::Named(picks) = &extrude.profile.picks else {
        panic!("expected named profile pick");
    };
    let PickTarget::Sketch(sketch_id) = &picks.as_slice()[0].target else {
        panic!("expected sketch pick");
    };
    assert!(sketch_id.as_str().contains("#markers:"));

    let sketch2_lines = design
        .sketch_entities
        .iter()
        .filter(|entity| &entity.sketch == sketch_id)
        .filter(|entity| {
            matches!(
                entity.definition,
                EntityDefinition::Free(PlanarCurve::Line { .. })
            )
        })
        .count();
    assert_eq!(sketch2_lines, 4);

    assert!(!result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == SldprtLossCode::FeatureInputSupportFaceRetained.kind()));
    assert!(!result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == SldprtLossCode::SketchMarkerReadingUnbound.kind()));
    assert_valid(&result);
}
