// SPDX-License-Identifier: Apache-2.0
//! Fixed reference-plane frame and coordinate-system projection tests.

use std::io::Cursor;

use cadmpeg_ir::codec::{Codec, DecodeOptions};

use crate::test_support::container::make_block;
use crate::test_support::container::sldprt_with_body;
use crate::test_support::history::resolved_feature_classes_with_ids;
use crate::test_support::parasolid::triangle_body;
use crate::SldprtCodec;

#[test]
fn decode_projects_fixed_reference_plane_frame() {
    use cadmpeg_ir::design::feature::FeatureOperation;
    use cadmpeg_ir::design::ops::datum::DatumElement;
    use cadmpeg_ir::math::{Point3, Vector3};

    let mut resolved = resolved_feature_classes_with_ids(&[("moRefPlane_c", "Plano", 42)]);
    resolved.extend_from_slice(&[0xff, 0xff, 0x01, 0x00]);
    resolved.extend_from_slice(
        &u16::try_from("moFixedRefPlnData_c".len())
            .unwrap()
            .to_le_bytes(),
    );
    resolved.extend_from_slice(b"moFixedRefPlnData_c");
    let mut frame = [0u8; 97];
    frame[0..8].copy_from_slice(&2.5f64.to_le_bytes());
    frame[8..16].copy_from_slice(&(-0.25f64).to_le_bytes());
    frame[16..24].copy_from_slice(&1.5f64.to_le_bytes());
    frame[24..32].copy_from_slice(&(-1.0f64).to_le_bytes());
    frame[32..40].copy_from_slice(&0.0f64.to_le_bytes());
    frame[40..48].copy_from_slice(&0.0f64.to_le_bytes());
    frame[48] = 1;
    frame[49..57].copy_from_slice(&0.0f64.to_le_bytes());
    frame[57..65].copy_from_slice(&0.0f64.to_le_bytes());
    frame[65..73].copy_from_slice(&(-1.0f64).to_le_bytes());
    frame[73..81].copy_from_slice(&0.0f64.to_le_bytes());
    frame[81..89].copy_from_slice(&(-1.0f64).to_le_bytes());
    frame[89..97].copy_from_slice(&0.0f64.to_le_bytes());
    resolved.extend_from_slice(&frame);

    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        br#"<Keywords><Feature Name="Plano" Type="Plano" id="42"/></Keywords>"#,
    ));
    source.extend(make_block(
        0x42,
        "Contents/Config-0-ResolvedFeatures",
        &resolved,
    ));
    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    let FeatureOperation::Datum(datum) = &decoded.ir().design.features[0].definition.operation
    else {
        panic!("datum")
    };
    let DatumElement::Plane(plane) = &datum.element else {
        panic!("plane")
    };
    let frame = plane.resolved.as_ref().unwrap();
    assert!(
        matches!(
            frame.origin.get(),
            Point3 {
                x: 2500.0,
                y: -250.0,
                z: 1500.0,
            }
        ) && matches!(
            *frame.normal.as_raw(),
            Vector3 {
                x: -1.0,
                y: 0.0,
                z: 0.0,
            }
        ) && matches!(
            *frame.x_axis.as_raw(),
            Vector3 {
                x: 0.0,
                y: 0.0,
                z: -1.0,
            }
        )
    );
}

#[test]
fn decode_rejects_nonorthogonal_fixed_reference_plane_frame() {
    use cadmpeg_ir::design::feature::FeatureOperation;
    use cadmpeg_ir::design::ops::datum::DatumElement;

    let mut resolved = resolved_feature_classes_with_ids(&[("moRefPlane_c", "Plane", 42)]);
    resolved.extend_from_slice(&[0xff, 0xff, 0x01, 0x00]);
    resolved.extend_from_slice(
        &u16::try_from("moFixedRefPlnData_c".len())
            .unwrap()
            .to_le_bytes(),
    );
    resolved.extend_from_slice(b"moFixedRefPlnData_c");
    let mut frame = [0u8; 97];
    frame[24..32].copy_from_slice(&1.0f64.to_le_bytes());
    frame[48] = 1;
    frame[49..57].copy_from_slice(&1.0f64.to_le_bytes());
    frame[73..81].copy_from_slice(&1.0f64.to_le_bytes());
    resolved.extend_from_slice(&frame);

    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        br#"<Keywords><Feature Name="Plane" Type="Plane" id="42"/></Keywords>"#,
    ));
    source.extend(make_block(
        0x42,
        "Contents/Config-0-ResolvedFeatures",
        &resolved,
    ));
    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    let FeatureOperation::Datum(datum) = &decoded.ir().design.features[0].definition.operation
    else {
        panic!("datum")
    };
    let DatumElement::Plane(plane) = &datum.element else {
        panic!("plane")
    };
    assert!(plane.resolved.is_none());
}

#[test]
fn incomplete_coordinate_system_projects_as_typed_unresolved() {
    use cadmpeg_ir::design::feature::FeatureOperation;
    use cadmpeg_ir::design::ops::datum::DatumElement;

    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        br#"<Keywords><Feature Name="Fixture" Type="Coordinate System" id="28"/></Keywords>"#,
    ));
    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();

    let FeatureOperation::Datum(datum) = &decoded.ir().design.features[0].definition.operation
    else {
        panic!("datum")
    };
    let DatumElement::Frame(frame) = &datum.element else {
        panic!("frame")
    };
    assert!(frame.resolved.is_none());
}

#[test]
fn repeated_block_instances_pair_definition_indices_with_definitions_in_stream_order() {
    use super::definitions_by_index;
    use std::collections::HashMap;

    let paired = definitions_by_index(&[0x20, 0x15, 0x20], &[650, 700]);
    assert_eq!(paired, HashMap::from([(0x15, 650), (0x20, 700)]));
    // One index cannot tell which of two definitions it names.
    assert!(definitions_by_index(&[0x20], &[650, 700]).is_empty());
}

/// The type token of a block instance is the name of its definition and `-`. A name that two
/// definitions share names neither.
#[test]
fn a_block_instance_names_its_definition_by_its_type_token() {
    use std::collections::BTreeMap;

    let record =
        |ordinal: u32, source: u32, name: &str, kind: &str, class: &str| crate::records::Feature {
            id: format!("sldprt:history:feature#{ordinal}"),
            parent: "history".into(),
            xml_tag: "Feature".into(),
            tree_parent: None,
            source_id: crate::records::FeatureSource::from_value(source),
            ordinal,
            name: name.into(),
            kind: kind.into(),
            input_class: Some(class.into()),
            suppressed: false,
            parameters: BTreeMap::new(),
            dimension_properties: BTreeMap::new(),
            properties: BTreeMap::new(),
            text: None,
            content: Vec::new(),
        };
    let definition =
        |ordinal, source, name| record(ordinal, source, name, "Block", "moSketchBlockDef_c");
    let instance =
        |ordinal, source, kind| record(ordinal, source, "Node", kind, "moSketchBlockInst_c");
    let features = [
        definition(0, 10, "Slot"),
        definition(1, 11, "Twin"),
        definition(2, 12, "Twin"),
        instance(3, 20, "Slot-"),
        instance(4, 21, "Twin-"),
        instance(5, 22, "Slot"),
        record(6, 23, "Node", "Slot-", "moExtrusion_c"),
    ];
    assert_eq!(super::definitions_by_type_token(&features), [(3, 10)]);
}
