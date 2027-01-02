// SPDX-License-Identifier: Apache-2.0
//! End-to-end contracts over synthesized `OpenNURBS` archives.

use cadmpeg_test_support::EditableDecodeResult;

use std::collections::BTreeMap;
use std::fs;
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::process::Command;

use cadmpeg_core::decode::InspectOptions;
use cadmpeg_ir::codec::{Codec, Confidence, DecodeOptions};
use cadmpeg_ir::pmi::{
    MeasuredAlong, MeasuredIn, Placement, PmiDimensionKind, PmiQuantity, PresentationForm,
};
use cadmpeg_ir::report::Severity;
use cadmpeg_ir::scalar::{FiniteVector, NonzeroVector};
use cadmpeg_ir::transform::Transform;

use crate::chunks::ArchiveVersion;
use crate::test_support::test_archive as support;
use crate::test_support::test_dump::{
    anonymous_chunk, class_userdata_v2_with_class_and_item_direct_payload,
    class_userdata_v2_with_direct_payload, class_wrapper, class_wrapper_with_userdata, crc_chunk,
    crc_chunk_excluding, fixed_attributes, long_chunk, minimal_document, nested_crc_chunk,
    object_record_with_class_userdata, object_record_with_payload, short_chunk, table,
    units_record, utf16_bytes, MESH_CLASS, POINT_CLASS,
};
use crate::{RhinoArchiveVersion, RhinoCodec};
mod angular_dimension_userdata;
mod annotations_userdata;
mod definition_diagnostics;
mod dimension_userdata;
mod fixtures;
mod hatch_userdata;
mod layer_userdata;
mod material_userdata;
mod measured_geometry;
mod mesh_modifiers_userdata;
mod mesh_userdata;
mod object_attributes_userdata;
mod settings_userdata;
mod undeclared_archive_word;
mod unit_binding;
mod unknown_userdata;
mod v5_hatch_extra_userdata;
mod views_userdata;
fn decode(bytes: Vec<u8>) -> EditableDecodeResult {
    EditableDecodeResult::from(
        RhinoCodec
            .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
            .expect("synthesized 3DM archive should decode"),
    )
}
fn assert_valid(result: &EditableDecodeResult) {
    let validation =
        cadmpeg_check::validate::validate_neutral(result.ir()).expect("validate the neutral model");
    assert!(validation.is_ok(), "{validation:#?}");
    assert!(result.ir().native.namespace_any("rhino").is_some());
}

fn document_with_table_record(archive: ArchiveVersion, typecode: u32, record: &[u8]) -> Vec<u8> {
    let point = object_record_with_payload(
        archive,
        1,
        POINT_CLASS,
        &support::point_payload([4.0, 5.0, 6.0]),
    );
    minimal_document(
        "50",
        &[
            table(archive, 0x1000_0014, &[]),
            table(archive, 0x1000_0015, &[units_record(archive, 2)]),
            table(archive, typecode, &[record.to_vec()]),
            table(archive, 0x1000_0013, &[point]),
        ],
    )
}

#[track_caller]
fn assert_retained_table_record(
    result: &EditableDecodeResult,
    prefix: &str,
    record: &[u8],
    expectation: &str,
) {
    let (_, retained) = result
        .source_fidelity()
        .retained_records()
        .iter()
        .find(|(id, _)| id.as_str().starts_with(prefix))
        .expect(expectation);
    assert_eq!(retained.data(), Some(record));
}

#[track_caller]
fn assert_retained_without_unit_binding(
    unit: Option<i32>,
    record: &[u8],
    prefix: &str,
    code: &cadmpeg_ir::report::loss::LossKind,
) -> EditableDecodeResult {
    let archive = ArchiveVersion::V8;
    let mut records = unit
        .map(|value| vec![units_record(archive, value)])
        .unwrap_or_default();
    records.push(record.to_vec());
    let result = decode(minimal_document(
        "80",
        &[
            table(archive, 0x1000_0014, &[]),
            table(archive, 0x1000_0015, &records),
            table(archive, 0x1000_0013, &[]),
        ],
    ));
    assert!(
        result
            .source_fidelity()
            .retained_records()
            .iter()
            .any(|(id, retained)| {
                id.as_str().starts_with(prefix) && retained.data() == Some(record)
            }),
        "unit {unit:?} source was not retained"
    );
    assert!(result.report().losses.iter().any(|loss| {
        loss.code == *code
            && loss
                .message
                .contains("no physical millimetre binding (unavailable)")
    }));
    assert_valid(&result);
    result
}

fn decode_object(writer_version: i64, record: &[u8]) -> EditableDecodeResult {
    decode(support::archive_writer(
        "50",
        writer_version,
        &[record.to_vec()],
    ))
}

#[track_caller]
fn assert_retained_object(result: &EditableDecodeResult, record: &[u8], expectation: &str) {
    let retained = result
        .source_fidelity()
        .retained_record("rhino:object:record#000000")
        .expect(expectation);
    assert_eq!(retained.data(), Some(record));
}

fn object_presentation(result: &EditableDecodeResult) -> &cadmpeg_ir::native::NativeRecord {
    let arena = &result.ir().native.namespace_any("rhino").unwrap().arenas()["object_presentation"];
    assert_eq!(arena.len(), 1);
    &arena[0]
}

#[track_caller]
fn assert_point_and_retention(result: &EditableDecodeResult, record: &[u8]) {
    assert_eq!(result.ir().geometry.points.len(), 1);
    assert_eq!(
        result.ir().geometry.points[0].position().get(),
        cadmpeg_ir::math::Point3::new(1.25, -2.5, 3.75)
    );
    let presentation = object_presentation(result);
    assert!(presentation.field("layer_index").is_some());
    assert_retained_object(result, record, "object record is retained");
}

#[test]
fn the_topology_around_stored_points_is_derived() {
    for (object_type, class, payload, points) in [
        (1, POINT_CLASS, support::point_payload([1.0, 2.0, 3.0]), 1),
        (
            2,
            support::POINT_CLOUD_CLASS,
            support::point_cloud_payload(&[[1.0, 2.0, 3.0], [4.0, 5.0, 6.0]]),
            2,
        ),
    ] {
        let object = support::object_record(object_type, class, &payload);
        let result = decode(support::archive_version("70", &[object]));
        let geometry = &result.ir().geometry;
        assert_eq!(geometry.points.len(), points);
        assert_eq!(geometry.vertices.len(), points);
        let exactness = result.source_fidelity().annotations.exactness();
        for built in geometry
            .vertices
            .iter()
            .map(|vertex| vertex.id.as_str())
            .chain([
                geometry.shells[0].id.as_str(),
                geometry.regions[0].id.as_str(),
                geometry.bodies[0].id.as_str(),
            ])
        {
            let note = exactness.get(built).expect("a built record has a mark");
            assert_eq!(note.entity(), cadmpeg_ir::Exactness::Derived, "{built}");
        }
        for stored in &geometry.points {
            assert!(!exactness.contains_key(stored.id.as_str()), "{}", stored.id);
        }
    }
}

#[test]
fn archive_pipeline_aligns_versions_detection_inspection_units_and_container_only_modes() {
    for version in ["50", "60", "70", "80"] {
        let object =
            support::object_record(1, POINT_CLASS, &support::point_payload([1.0, 2.0, 3.0]));
        let bytes = support::archive_version(version, &[object]);
        assert_eq!(
            cadmpeg_test_support::detection::confidence(&RhinoCodec, &bytes),
            Confidence::High
        );
        let summary = RhinoCodec
            .inspect(&mut Cursor::new(&bytes), &InspectOptions::default())
            .expect("3DM inspection");
        assert_eq!(summary.format(), "rhino");
        assert!(summary.notes.iter().any(|note| note.contains(version)));
        let result = decode(bytes.clone());
        assert_eq!(result.ir().geometry.points.len(), 1);
        assert_valid(&result);
        let container = EditableDecodeResult::from(
            RhinoCodec
                .decode(
                    &mut Cursor::new(bytes),
                    &DecodeOptions {
                        demand: cadmpeg_core::decode::DecodeDepth::Container.into(),
                        ..DecodeOptions::default()
                    },
                )
                .expect("container-only 3DM decode"),
        );
        assert!(container.report().container_only());
        assert!(container.ir().geometry.points.is_empty());
    }
}
#[test]
fn a_rotated_extrusion_cap_pcurve_is_the_planar_projection_the_writer_checks() {
    let length = 29.0_f64.sqrt();
    let objects = vec![support::object_record(
        0x10,
        support::EXTRUSION_CLASS,
        &crate::extrusion::tests::capped_payload_with_up([2.0 / length, 5.0 / length, 0.0]),
    )];
    let result = decode(support::archive_writer("80", 202_608_010, &objects));
    assert_valid(&result);
    let caps = result
        .ir()
        .geometry
        .pcurves
        .iter()
        .filter(|pcurve| pcurve.id.as_str().contains(".cap-"))
        .count();
    assert_eq!(caps, 2);
    let mut bytes = Vec::new();
    let report = crate::test_support::plan_at(crate::RhinoArchiveVersion::V8, result.ir())
        .and_then(|plan| plan.write_to(&mut bytes))
        .expect("the writer writes the extrusion");
    let mismatches = report
        .losses
        .iter()
        .filter(|loss| loss.message.contains("pcurve"))
        .map(|loss| loss.message.clone())
        .collect::<Vec<_>>();
    assert!(mismatches.is_empty(), "{mismatches:?}");
}

#[test]
fn writer_pipeline_round_trips_supported_versions_and_connected_source_less_topology() {
    let mut point_ir = cadmpeg_ir::CadIr::empty();
    point_ir
        .geometry
        .points
        .push(cadmpeg_ir::topology::Point::new(
            cadmpeg_ir::ids::PointId::mint("rhino:integration:point#0").expect("identity grammar"),
            cadmpeg_ir::scalar::FinitePoint3::new(cadmpeg_ir::math::Point3::new(1.25, -2.5, 3.75))
                .expect("a finite position is a point"),
            None,
        ));
    for version in [
        crate::RhinoArchiveVersion::V5,
        crate::RhinoArchiveVersion::V6,
        crate::RhinoArchiveVersion::V7,
        crate::RhinoArchiveVersion::V8,
    ] {
        let mut bytes = Vec::new();
        crate::test_support::plan_at(version, &point_ir)
            .and_then(|plan| plan.write_to(&mut bytes))
            .unwrap();
        let result = decode(bytes);
        assert_eq!(
            result.ir().geometry.points[0].position().get(),
            point_ir.geometry.points[0].position().get()
        );
        assert_valid(&result);
    }

    let (mut sheet, _, _) = decode(support::archive(&[support::object_record(
        0x10,
        support::BREP_CLASS,
        &support::brep_payload(false),
    )]))
    .into_parts();
    sheet.source = None;
    sheet
        .native
        .own_remove(cadmpeg_ir::codec::Codec::native_token(&crate::RhinoCodec));
    for curve in &mut sheet.geometry.curves {
        curve.source_object = None;
    }
    for surface in &mut sheet.geometry.surfaces {
        surface.source_object = None;
    }
    for point in &mut sheet.geometry.points {
        point.source_object = None;
    }
    let mut bytes = Vec::new();
    crate::test_support::plan_at(RhinoArchiveVersion::V8, &sheet)
        .and_then(|plan| plan.write_to(&mut bytes))
        .unwrap();
    let result = decode(bytes);
    assert_eq!(result.ir().geometry.faces.len(), 1);
    assert_valid(&result);
}

#[test]
fn application_text_states_no_control_character_and_no_blank_attribute() {
    let archive = ArchiveVersion::V8;
    let mut application = vec![0x10];
    for text in ["ap\u{1}p", "", "details"] {
        application.extend(utf16_bytes(text));
    }
    let result = decode(minimal_document(
        "80",
        &[
            table(
                archive,
                0x1000_0014,
                &[crc_chunk(archive, 0x2000_8024, &application)],
            ),
            table(archive, 0x1000_0015, &[]),
            table(archive, 0x1000_0013, &[]),
        ],
    ));
    let source = result.ir().source.as_ref().expect("source metadata");
    assert_eq!(source.attributes["application_name"], "app");
    assert_eq!(source.attributes.get("application_url"), None);
    assert_eq!(source.attributes["application_details"], "details");
    assert!(result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == crate::loss::RhinoLossCode::HeaderControlsOmitted.kind()));
}

#[test]
fn registered_future_object_major_is_retained_without_known_prefix() {
    let mut future_point = support::point_payload([1.0, 2.0, 3.0]);
    future_point[0] = 0x20;
    future_point.extend([0xde, 0xad]);
    let future_record = support::object_record(1, POINT_CLASS, &future_point);
    let valid_record =
        support::object_record(1, POINT_CLASS, &support::point_payload([4.0, 5.0, 6.0]));
    let result = decode(support::archive(&[future_record.clone(), valid_record]));

    assert_eq!(result.ir().geometry.points.len(), 1);
    let retained = result
        .source_fidelity()
        .retained_record("rhino:object:record#000000")
        .expect("future-major object record is retained");
    assert_eq!(retained.data(), Some(future_record.as_slice()));
    assert!(result.report().losses.iter().any(|loss| {
        loss.code == cadmpeg_ir::unknown::part::record_undecoded_kind()
            && loss.message.contains("unsupported version")
    }));
    assert!(result.report().losses.iter().any(|loss| {
        loss.code == crate::loss::RhinoLossCode::ObjectRecordCensus.kind()
            && loss.message.contains("decoded 1/2 Rhino object records")
    }));
    assert_valid(&result);
}

#[test]
fn registered_future_table_major_is_retained_without_known_prefix() {
    let archive = ArchiveVersion::V5;
    let group_class = crate::wire::Uuid::from_canonical([
        0x72, 0x1d, 0x9f, 0x97, 0x36, 0x45, 0x44, 0xc4, 0x8b, 0xe6, 0xb2, 0xcf, 0x69, 0x7d, 0x25,
        0xce,
    ])
    .to_wire();
    let mut future_group_payload = vec![0x21];
    future_group_payload.extend(7_i32.to_le_bytes());
    future_group_payload.extend(utf16_bytes("future group"));
    future_group_payload.extend([0_u8; 16]);
    future_group_payload.extend([0xde, 0xad]);
    let future_group = nested_crc_chunk(
        archive,
        0x2000_8073,
        &class_wrapper(archive, group_class, &future_group_payload),
    );
    let bytes = document_with_table_record(archive, 0x1000_0018, &future_group);
    let mut pinned = DecodeOptions::default();
    pinned.strictness.pinned = true;
    RhinoCodec
        .decode(&mut Cursor::new(bytes.clone()), &pinned)
        .expect("a pinned decode accepts an undecoded future-major table record");
    let result = decode(bytes);

    assert_eq!(result.ir().geometry.points.len(), 1);
    assert_retained_table_record(
        &result,
        "rhino:opaque:record#10000018-20008073-",
        &future_group,
        "future-major table record is retained",
    );
    assert!(result.report().losses.iter().any(|loss| {
        loss.code == cadmpeg_ir::unknown::part::record_undecoded_kind()
            && loss.message.contains("could not be transferred")
    }));
    assert_valid(&result);
}
#[test]
fn material_rdk_userdata_is_retained_as_callback_owned_source() {
    let archive = ArchiveVersion::V5;
    let material_class = crate::wire::Uuid::from_canonical([
        0x60, 0xb5, 0xdb, 0xbc, 0xe6, 0x60, 0x11, 0xd3, 0xbf, 0xe4, 0x00, 0x10, 0x83, 0x01, 0x22,
        0xf0,
    ])
    .to_wire();
    let mut material_payload = [[0x11; 16].as_slice(), 7_i32.to_le_bytes().as_slice()].concat();
    material_payload.extend(utf16_bytes("rdk material"));
    material_payload.extend([0x22; 16]);
    for color in [
        [1, 2, 3, 4],
        [5, 6, 7, 8],
        [9, 10, 11, 12],
        [13, 14, 15, 16],
        [17, 18, 19, 20],
        [21, 22, 23, 24],
    ] {
        material_payload.extend(color);
    }
    for value in [1.5_f64, 0.25, 64.0, 0.1] {
        material_payload.extend(value.to_le_bytes());
    }
    material_payload.extend(anonymous_chunk(archive, 0, &0_i32.to_le_bytes()));
    let mut material_class_data = vec![0x20];
    material_class_data.extend(anonymous_chunk(archive, 0, &material_payload));

    let xml = b"<xml><render-content-manager-data><material instance-id=\"44444444-4444-4444-4444-444444444444\"/></render-content-manager-data></xml>\0";
    let rdk_payload = [
        2_i32.to_le_bytes().as_slice(),
        (i32::try_from(xml.len()).expect("fixture value fits i32"))
            .to_le_bytes()
            .as_slice(),
        xml.as_slice(),
    ]
    .concat();
    let userdata = class_userdata_v2_with_class_and_item_direct_payload(
        archive,
        crate::wire::Uuid::from_canonical([
            0xaf, 0xa8, 0x27, 0x72, 0x15, 0x25, 0x43, 0xdd, 0xa6, 0x3c, 0xc8, 0x4a, 0xc5, 0x80,
            0x69, 0x11,
        ])
        .to_wire(),
        crate::wire::Uuid::from_canonical([
            0xb6, 0x3e, 0xd0, 0x79, 0xcf, 0x67, 0x41, 0x6c, 0x80, 0x0d, 0x22, 0x02, 0x3a, 0xe1,
            0xbe, 0x21,
        ])
        .to_wire(),
        crate::wire::Uuid::from_canonical([
            0x16, 0x59, 0x2d, 0x58, 0x4a, 0x2f, 0x40, 0x1d, 0xbf, 0x5e, 0x3b, 0x87, 0x74, 0x1c,
            0x1b, 0x1b,
        ])
        .to_wire(),
        50,
        0,
        &rdk_payload,
    );
    let material_class_wrapper =
        class_wrapper_with_userdata(archive, material_class, &material_class_data, &userdata);
    let material_record = nested_crc_chunk(archive, 0x2000_8040, &material_class_wrapper);
    let bytes = document_with_table_record(archive, 0x1000_0010, &material_record);
    let result = decode(bytes);

    assert_eq!(result.ir().geometry.points.len(), 1);
    let materials = &result.ir().native.namespace_any("rhino").unwrap().arenas()["materials"];
    assert_eq!(materials.len(), 1);
    assert_eq!(
        materials[0]
            .field("name")
            .and_then(|value| value.as_str().map(str::to_owned)),
        Some("rdk material".to_owned())
    );
    assert!(materials[0]
        .field("rdk_instance_uuid")
        .and_then(|value| value.as_str().map(str::to_owned))
        .is_none());
    assert_retained_table_record(
        &result,
        "rhino:opaque:record#10000010-20008040-",
        &material_record,
        "callback-owned RDK material record is retained",
    );
    assert!(result.report().losses.iter().any(|loss| {
        loss.message.contains("RDK material userdata")
            && loss.message.contains("could not be transferred")
    }));
    assert_valid(&result);
}

#[test]
fn object_user_string_userdata_future_payload_is_retained_with_typed_geometry() {
    let archive = ArchiveVersion::V5;
    let future_list_payload = crc_chunk(
        archive,
        0x4000_8000,
        &[
            2_i32.to_le_bytes().as_slice(),
            0_i32.to_le_bytes().as_slice(),
        ]
        .concat(),
    );
    let userdata = class_userdata_v2_with_direct_payload(
        archive,
        crate::objects::USER_STRING_LIST.to_wire(),
        crate::wire::Uuid::from_canonical([
            0x17, 0xb3, 0xec, 0xda, 0x17, 0xba, 0x4e, 0x45, 0x9e, 0x67, 0xa2, 0xb8, 0xd9, 0xbe,
            0x52, 0x0d,
        ])
        .to_wire(),
        50,
        0,
        &future_list_payload,
    );
    let object_type = short_chunk(archive, 0x8200_0071, 1);
    let class = class_wrapper_with_userdata(
        archive,
        POINT_CLASS,
        &support::point_payload([1.0, 2.0, 3.0]),
        &userdata,
    );
    let attributes = crc_chunk(archive, 0x0200_8072, &fixed_attributes(0, 0, Some(true)));
    let object_end = short_chunk(archive, 0x8200_007f, 0);
    let object_record = nested_crc_chunk(
        archive,
        0x2000_8070 | crate::chunks::TCODE_CRC,
        &[object_type, class, attributes, object_end].concat(),
    );
    let following_point = object_record_with_payload(
        archive,
        1,
        POINT_CLASS,
        &support::point_payload([4.0, 5.0, 6.0]),
    );
    let units = units_record(archive, 2);
    let bytes = minimal_document(
        "50",
        &[
            table(archive, 0x1000_0014, &[]),
            table(archive, 0x1000_0015, &[units]),
            table(
                archive,
                0x1000_0013,
                &[object_record.clone(), following_point],
            ),
        ],
    );
    let result = decode(bytes);

    assert_eq!(result.ir().geometry.points.len(), 2);
    let presentation =
        &result.ir().native.namespace_any("rhino").unwrap().arenas()["object_presentation"];
    assert_eq!(presentation.len(), 1);
    assert_ne!(
        presentation[0]
            .field("user_strings")
            .and_then(|value| value.as_array().map(|values| !values.is_empty())),
        Some(true)
    );
    let retained = result
        .source_fidelity()
        .retained_record("rhino:object:record#000000")
        .expect("future object userdata record is retained");
    assert_eq!(retained.data(), Some(object_record.as_slice()));
    assert!(result.report().losses.iter().any(|loss| {
        loss.message.contains("object user-string userdata") && loss.message.contains("unsupported")
    }));
    assert_valid(&result);
}

#[test]
fn mesh_subd_proxy_future_payload_retains_parent_mesh_record() {
    let archive = ArchiveVersion::V5;
    let future_proxy_payload = crc_chunk(
        archive,
        0x4000_8000,
        &[
            2_i32.to_le_bytes().as_slice(),
            0_i32.to_le_bytes().as_slice(),
        ]
        .concat(),
    );
    let userdata = class_userdata_v2_with_direct_payload(
        archive,
        crate::subd::SUBD_MESH_PROXY_USERDATA.to_wire(),
        crate::wire::Uuid::from_canonical([
            0x7b, 0x0b, 0x58, 0x5d, 0x7a, 0x31, 0x45, 0xd0, 0x92, 0x5e, 0xbd, 0xd7, 0xdd, 0xf3,
            0xe4, 0xe3,
        ])
        .to_wire(),
        50,
        0,
        &future_proxy_payload,
    );
    let mesh_record = object_record_with_class_userdata(
        archive,
        0x20,
        MESH_CLASS,
        &support::mesh_payload(3, 5, false, true),
        &userdata,
    );
    let following_point = object_record_with_payload(
        archive,
        1,
        POINT_CLASS,
        &support::point_payload([4.0, 5.0, 6.0]),
    );
    let bytes = support::archive_writer("50", 202_608_010, &[mesh_record.clone(), following_point]);
    let result = decode(bytes);

    assert_eq!(result.ir().model.tessellations.len(), 1);
    assert!(result.ir().geometry.subds.is_empty());
    assert!(result.report().losses.iter().any(|loss| {
        loss.message.contains("SubD mesh proxy dropped")
            && loss.message.contains("parent mesh retained")
    }));
    assert_retained_object(
        &result,
        &mesh_record,
        "future SubD proxy object record is retained",
    );
    assert_valid(&result);
}

#[test]
fn repeated_subd_proxy_userdata_charges_duplicate_record_resolved() {
    let archive = ArchiveVersion::V5;
    let proxy_payload = anonymous_chunk(
        archive,
        0x4000_8000,
        &[
            2_i32.to_le_bytes().as_slice(),
            0_i32.to_le_bytes().as_slice(),
        ]
        .concat(),
    );
    let item = class_userdata_v2_with_direct_payload(
        archive,
        crate::subd::SUBD_MESH_PROXY_USERDATA.to_wire(),
        crate::wire::Uuid::from_canonical([
            0x7b, 0x0b, 0x58, 0x5d, 0x7a, 0x31, 0x45, 0xd0, 0x92, 0x5e, 0xbd, 0xd7, 0xdd, 0xf3,
            0xe4, 0xe3,
        ])
        .to_wire(),
        50,
        0,
        &proxy_payload,
    );
    let mesh_record = object_record_with_class_userdata(
        archive,
        0x20,
        MESH_CLASS,
        &support::mesh_payload(3, 5, false, true),
        &[item.clone(), item].concat(),
    );
    let result = decode(support::archive_writer("50", 202_608_010, &[mesh_record]));
    assert!(
        result
            .report()
            .losses
            .iter()
            .any(|loss| loss.code == crate::loss::RhinoLossCode::DuplicateRecordResolved.kind()),
        "expected DuplicateRecordResolved for repeated SUBD_MESH_PROXY_USERDATA: {:?}",
        result.report().losses
    );
    assert_valid(&result);
}

#[test]
fn the_stored_states_of_a_mesh_are_no_content() {
    let archive = ArchiveVersion::V5;
    let decode_with = |states: [u8; 3]| {
        let mut payload = support::mesh_payload(3, 5, false, true);
        let at = payload.len() - states.len();
        payload[at..].copy_from_slice(&states);
        let mesh = object_record_with_payload(archive, 0x20, MESH_CLASS, &payload);
        let result = decode(support::archive_writer("50", 202_608_010, &[mesh]));
        assert_valid(&result);
        assert_eq!(result.ir().model.tessellations.len(), 1);
        assert!(
            !result.report().losses.iter().any(|loss| {
                loss.code == crate::loss::RhinoLossCode::ObjectDecodeDiagnostic.kind()
            }),
            "{states:?}"
        );
        result.ir().model.tessellations.clone()
    };
    let unset = decode_with([0, 0, 0]);
    for states in [[1, 1, 1], [2, 2, 2], [1, 2, 3], [0xff, 4, 9]] {
        assert_eq!(decode_with(states), unset, "{states:?}");
    }
}

#[test]
fn record_warnings_group_by_the_class_of_the_record() {
    let archive = ArchiveVersion::V5;
    let turn = [0.0, std::f64::consts::TAU];
    let mut arc = support::arc_payload(turn, turn);
    let dimension = arc.len() - 4;
    arc[dimension..].copy_from_slice(&7_i32.to_le_bytes());
    let mesh = |unread: usize| {
        let mut payload = support::mesh_payload(3, 5, false, true);
        payload.resize(payload.len() + unread, 0);
        object_record_with_payload(archive, 0x20, MESH_CLASS, &payload)
    };
    let result = decode(support::archive_writer(
        "50",
        202_608_010,
        &[
            object_record_with_payload(archive, 4, support::ARC_CLASS, &arc),
            mesh(3),
            mesh(5),
        ],
    ));
    assert_valid(&result);
    assert_eq!(
        cadmpeg_test_support::losses::charged_kind(
            &result.report().losses,
            &crate::loss::RhinoLossCode::ObjectDecodeDiagnostic.kind()
        ),
        [
            "4ed7d4e4-e947-11d3-bfe5-0010830122f0: 2 decode warnings; first: \
             rhino:object:record#000001: ON_Mesh skipped 3 trailing bytes",
            "cf33be2a-09b4-11d4-bffb-0010830122f0: rhino:object:record#000000: \
             arc dimension 7 normalized to native 3D",
        ]
    );
}

#[test]
fn brep_nested_mesh_userdata_future_payload_retains_parent_record() {
    let archive = ArchiveVersion::V5;
    let future_ngon_payload = crc_chunk(
        archive,
        0x4000_8000,
        &[
            2_i32.to_le_bytes().as_slice(),
            0_i32.to_le_bytes().as_slice(),
        ]
        .concat(),
    );
    let userdata = class_userdata_v2_with_direct_payload(
        archive,
        crate::mesh::V4V5_MESH_NGON_USERDATA.to_wire(),
        crate::wire::Uuid::from_canonical([
            0x17, 0xb3, 0xec, 0xda, 0x17, 0xba, 0x4e, 0x45, 0x9e, 0x67, 0xa2, 0xb8, 0xd9, 0xbe,
            0x52, 0x0d,
        ])
        .to_wire(),
        50,
        0,
        &future_ngon_payload,
    );
    let nested_class = class_wrapper_with_userdata(
        ArchiveVersion::V5,
        MESH_CLASS,
        &support::mesh_payload(3, 5, false, true),
        &userdata,
    );
    let mut mesh_side_body = vec![1_u8];
    mesh_side_body.extend(nested_class);
    let nested_class_range = 1..mesh_side_body.len();
    let mesh_side = crc_chunk_excluding(
        archive,
        0x4000_8000,
        &mesh_side_body,
        std::slice::from_ref(&nested_class_range),
    );
    let empty_mesh_side = crc_chunk(ArchiveVersion::V5, 0x4000_8000, &[0]);
    let mut brep_payload = support::brep_payload(false);
    let payload_end = brep_payload.len();
    let inline_region_start = (0..payload_end)
        .rev()
        .find(|offset| {
            crate::chunks::chunk_at(&brep_payload, *offset, payload_end, archive, false).is_ok_and(
                |chunk| chunk.typecode == 0x4000_8000 && chunk.next_offset() == payload_end,
            )
        })
        .expect("Brep fixture has an inline region wrapper");
    brep_payload.truncate(inline_region_start);
    brep_payload[0] = 0x32;
    let empty_positions = brep_payload
        .windows(empty_mesh_side.len())
        .enumerate()
        .filter_map(|(index, window)| (window == empty_mesh_side).then_some(index))
        .collect::<Vec<_>>();
    assert!(empty_positions.len() >= 2);
    let replace_at = empty_positions[empty_positions.len() - 2];
    brep_payload.splice(replace_at..replace_at + empty_mesh_side.len(), mesh_side);
    let object_type = short_chunk(archive, 0x8200_0071, 0x10);
    let class = class_wrapper(archive, support::BREP_CLASS, &brep_payload);
    let object_end = short_chunk(archive, 0x8200_007f, 0);
    let brep_record = nested_crc_chunk(
        archive,
        0x2000_8070 | crate::chunks::TCODE_CRC,
        &[object_type, class, object_end].concat(),
    );
    let following_point = object_record_with_payload(
        archive,
        1,
        POINT_CLASS,
        &support::point_payload([4.0, 5.0, 6.0]),
    );
    let bytes = support::archive(&[brep_record.clone(), following_point]);
    let result = decode(bytes);

    assert_eq!(result.ir().geometry.faces.len(), 1);
    assert_eq!(result.ir().model.tessellations.len(), 1);
    assert!(result.report().losses.iter().any(|loss| {
        loss.message.contains("V4/V5 mesh n-gon userdata") && loss.message.contains("dropped")
    }));
    let retained = result
        .source_fidelity()
        .retained_record("rhino:object:record#000000")
        .expect("nested mesh userdata object record is retained");
    assert_eq!(retained.data(), Some(brep_record.as_slice()));
    assert_valid(&result);
}

#[test]
fn future_settings_payload_is_retained_without_known_prefix() {
    let archive = ArchiveVersion::V5;
    let future_annotation = crc_chunk(archive, 0x2000_8034, &[0x20]);
    let valid_point = object_record_with_payload(
        archive,
        1,
        POINT_CLASS,
        &support::point_payload([4.0, 5.0, 6.0]),
    );
    let units = units_record(archive, 2);
    let bytes = minimal_document(
        "50",
        &[
            table(archive, 0x1000_0014, &[]),
            table(archive, 0x1000_0015, &[units, future_annotation.clone()]),
            table(archive, 0x1000_0013, &[valid_point]),
        ],
    );
    let result = decode(bytes);

    assert_eq!(result.ir().geometry.points.len(), 1);
    assert_retained_table_record(
        &result,
        "rhino:opaque:record#10000015-20008034-",
        &future_annotation,
        "future settings payload is retained",
    );
    assert_valid(&result);
}

/// Object types from `docs/formats/rhino_3dm.md` "object type values".
const HATCH_OBJECT_TYPE: i64 = 0x0001_0000;
const CURVE_OBJECT_TYPE: i64 = 0x0000_0004;

fn native_retention_archive() -> Vec<u8> {
    let hatch = support::object_record(
        HATCH_OBJECT_TYPE,
        crate::hatch::CLASS.to_wire(),
        &crate::hatch::tests::version_two_hatch_payload(),
    );
    let polyedge = support::object_record(
        CURVE_OBJECT_TYPE,
        crate::polyedge::CURVE_CLASS.to_wire(),
        &crate::polyedge::tests::polyedge_payload(),
    );
    support::archive(&[hatch, polyedge])
}

#[test]
fn native_retentions_are_charged_and_excluded_from_the_decoded_census() {
    let result = decode(native_retention_archive());
    let losses = &result.report().losses;

    assert!(losses.iter().any(|loss| {
        loss.code == crate::loss::RhinoLossCode::ObjectRecordCensus.kind()
            && loss.message.contains("decoded 0/2 Rhino object records")
    }));

    for code in [
        crate::loss::RhinoLossCode::HatchFillNotTransferred,
        crate::loss::RhinoLossCode::PolyedgeReferencesNotResolved,
    ] {
        let charged = losses
            .iter()
            .filter(|loss| loss.code == code.kind())
            .collect::<Vec<_>>();
        assert_eq!(charged.len(), 1, "{} not charged once", code.code());
        assert_eq!(charged[0].code, code.kind());
        assert_eq!(charged[0].severity, Severity::Warning);
        assert!(charged[0]
            .message
            .contains("framed and read 1 object record"));
        assert!(charged[0].provenance.is_some());
    }

    assert!(!losses.iter().any(|loss| {
        loss.code == crate::loss::RhinoLossCode::ObjectFamilyNotTransferred.kind()
    }));

    assert!(!result.ir().geometry.curves.is_empty());
    for kind in ["hatch", "polyedge_reference"] {
        crate::test_support::native_feature(result.ir(), kind);
    }
    assert!(result.report().geometry_transferred());
    assert_valid(&result);
}

#[test]
fn user_table_records_are_retained_as_complete_opaque_source_records() {
    let record = long_chunk(
        ArchiveVersion::V5,
        0x7000_0042,
        b"plug-in application bytes",
    );
    let expected = record.clone();
    let result = decode(support::archive_with_user_records(&[], &[record]));
    let (retained_id, retained) = result
        .source_fidelity()
        .retained_records()
        .iter()
        .find(|(id, _)| id.as_str().starts_with("rhino:opaque:record#"))
        .expect("user table record must be retained");
    assert!(retained_id.as_str().contains("-70000042-"));
    assert_eq!(
        retained.byte_len(),
        cadmpeg_core::decode::u64_from_index(expected.len())
    );
    assert_eq!(retained.data(), Some(expected.as_slice()));
}

/// Object type for annotation records, per `docs/formats/rhino_3dm.md`.
const ANNOTATION_OBJECT_TYPE: i64 = 0x0000_0200;
const MILLIMETERS_PER_UNIT: f64 = 1.0;

fn dimension_archive(dimstyle_wire: [u8; 16], text_point: Option<[f64; 2]>) -> Vec<u8> {
    let family = [3.0_f64, 4.0, 8.0, 9.0]
        .into_iter()
        .flat_map(f64::to_le_bytes)
        .collect::<Vec<_>>();
    let plane = crate::dimensions::tests::plane_bytes(
        DIMENSION_PLANE_ORIGIN,
        DIMENSION_PLANE_X,
        DIMENSION_PLANE_Y,
        [0.0, 0.0, 1.0, -DIMENSION_PLANE_ORIGIN[2]],
    );
    support::archive(&[support::object_record(
        ANNOTATION_OBJECT_TYPE,
        crate::dimensions::LINEAR.to_wire(),
        &crate::dimensions::tests::dimension_payload(1, &family, dimstyle_wire, &plane, text_point),
    )])
}

const DIMENSION_PLANE_ORIGIN: [f64; 3] = [10.0, 20.0, 30.0];
const DIMENSION_PLANE_X: [f64; 3] = [0.0, 1.0, 0.0];
const DIMENSION_PLANE_Y: [f64; 3] = [-1.0, 0.0, 0.0];

#[test]
fn a_dimension_states_what_it_measures_and_how_it_is_drawn() {
    let text_point = [2.0, 3.0];
    let result = decode(dimension_archive([0; 16], Some(text_point)));
    assert_eq!(result.ir().model.pmi.len(), 2);

    let record = &result
        .ir()
        .native_unknowns("rhino")
        .expect("required invariant")[0];
    for annotation in &result.ir().model.pmi {
        assert_eq!(
            annotation
                .native_ref
                .as_ref()
                .map(cadmpeg_ir::ids::Identity::as_str),
            Some(record.id.as_str())
        );
        assert!(record
            .links
            .iter()
            .any(|link| link.as_str() == annotation.id.as_str()));
    }

    let (annotation, dimension) = crate::test_support::dimension(result.ir());
    assert_eq!(dimension.dimension, PmiDimensionKind::Linear);
    assert_eq!(dimension.measured, Some(MeasuredIn::Model));
    assert_eq!(
        dimension.along,
        NonzeroVector::new(DIMENSION_PLANE_X).map(MeasuredAlong::Direction)
    );
    let value = dimension.literal_nominal().expect("persisted measurement");
    assert_eq!(value.quantity, PmiQuantity::Length);
    assert!(
        (value.value.get() - 3.0 * 2.0 * MILLIMETERS_PER_UNIT).abs() < 1.0e-12,
        "{value:?}"
    );
    assert!(!annotation
        .native_options
        .contains_key("rhino:detail_measured"));

    let (shown, presentation) = crate::test_support::presentation(result.ir());
    assert_eq!(presentation.semantics, vec![annotation.id.clone()]);
    assert!(!shown.native_options.contains_key("rhino:dimstyle_id"));
    let [x, y, o] = [DIMENSION_PLANE_X, DIMENSION_PLANE_Y, DIMENSION_PLANE_ORIGIN];
    let plane = Transform::affine(std::array::from_fn(|row| {
        [
            x[row],
            y[row],
            f64::from(u8::from(row == 2)),
            o[row] * MILLIMETERS_PER_UNIT,
        ]
    }));
    assert_eq!(
        presentation.placement,
        plane.map(|plane| Placement::Plane {
            plane,
            at: FiniteVector::new(text_point),
            rotation: None,
        })
    );
    let Some(PresentationForm::Dimension(display)) = &presentation.form else {
        panic!("a dimension's display: {:?}", presentation.form);
    };
    assert_eq!(
        display.anchors,
        [[0.0, 0.0], [3.0, 4.0]].map(|point| FiniteVector::new(point).expect("finite"))
    );
    assert_eq!(display.line_at, FiniteVector::new([8.0, 9.0]));

    assert_valid(&result);
}

#[test]
fn unresolvable_dimension_style_is_charged_and_named() {
    let dimstyle = [0x11; 16];
    let result = decode(dimension_archive(dimstyle, None));
    let (shown, presentation) = crate::test_support::presentation(result.ir());
    assert_eq!(
        shown.native_options.get("rhino:dimstyle_id"),
        Some(&crate::test_support::text_option(
            &crate::wire::Uuid::from_wire(dimstyle).to_string()
        ))
    );
    assert!(matches!(
        presentation.placement,
        Some(Placement::Plane { at: None, .. })
    ));

    let charged = result
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == crate::loss::RhinoLossCode::DimensionStyleUnresolved.kind())
        .count();
    assert_eq!(charged, 1);
    assert_valid(&result);
}

#[test]
fn several_dimensions_have_distinct_identities() {
    let family = [3.0_f64, 4.0, 8.0, 9.0]
        .into_iter()
        .flat_map(f64::to_le_bytes)
        .collect::<Vec<_>>();
    let record = |annotation_type: i32| {
        support::object_record(
            ANNOTATION_OBJECT_TYPE,
            crate::dimensions::LINEAR.to_wire(),
            &crate::dimensions::tests::dimension_payload(
                annotation_type,
                &family,
                [0; 16],
                &crate::dimensions::tests::plane_bytes(
                    DIMENSION_PLANE_ORIGIN,
                    DIMENSION_PLANE_X,
                    DIMENSION_PLANE_Y,
                    [0.0, 0.0, 1.0, -DIMENSION_PLANE_ORIGIN[2]],
                ),
                None,
            ),
        )
    };
    let result = decode(support::archive(&[record(1), record(5), record(1)]));
    let ids = result
        .ir()
        .model
        .pmi
        .iter()
        .map(|annotation| &annotation.id)
        .collect::<std::collections::BTreeSet<_>>();
    assert_eq!(ids.len(), 6);
    assert_valid(&result);
}

const BASELINE: [(u64, usize, usize); 7] = [
    (2, 1989, 2342),
    (3, 2413, 2477),
    (4, 47, 173),
    (50, 92, 198),
    (60, 28, 37),
    (70, 31, 46),
    (80, 24, 39),
];

const STRUCTURED_SOURCE_OBJECTS: usize = 6;
const STRUCTURED_TRANSFER: [(u64, usize, usize); 4] = [
    (50, 6, STRUCTURED_SOURCE_OBJECTS),
    (60, 6, STRUCTURED_SOURCE_OBJECTS),
    (70, 6, STRUCTURED_SOURCE_OBJECTS),
    (80, 6, STRUCTURED_SOURCE_OBJECTS),
];

fn files(root: &Path, output: &mut Vec<PathBuf>) {
    let mut entries = fs::read_dir(root)
        .expect("read openNURBS example directory")
        .map(|entry| entry.expect("read openNURBS example entry").path())
        .collect::<Vec<_>>();
    entries.sort();
    for path in entries {
        if path.is_dir() {
            files(&path, output);
        } else if path.extension().is_some_and(|extension| extension == "3dm") {
            output.push(path);
        }
    }
}

fn note_count(notes: &[String]) -> Option<(usize, usize)> {
    notes.iter().find_map(|note| {
        let rest = note.strip_prefix("decoded ")?;
        let fraction = rest.split_whitespace().next()?;
        let (decoded, total) = fraction.split_once('/')?;
        Some((decoded.parse().ok()?, total.parse().ok()?))
    })
}

fn archive_version(notes: &[String]) -> Option<u64> {
    notes
        .iter()
        .find_map(|note| note.strip_prefix("archive version ")?.parse().ok())
}

fn decode_counts(path: &Path) -> Option<(u64, usize, usize)> {
    let bytes = fs::read(path).expect("read 3DM witness");
    let inspect = RhinoCodec
        .inspect(&mut Cursor::new(bytes.clone()), &InspectOptions::default())
        .expect("inspect witness");
    let version = archive_version(&inspect.notes).expect("archive version note");
    let decoded = RhinoCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .ok()?;
    if version == 1 {
        return None;
    }
    let (supported, total) = note_count(&decoded.report().notes).unwrap_or((0, 0));
    if supported < total && std::env::var_os("RHINO_WITNESS_DIAGNOSTICS").is_some() {
        eprintln!("{}: {supported}/{total}", path.display());
        for loss in &decoded.report().losses {
            eprintln!("  {}: {}", loss.code, loss.message);
        }
    }
    let validation = cadmpeg_check::validate::validate_neutral(decoded.ir())
        .expect("validate the neutral model");
    assert!(
        validation.findings.iter().all(|finding| !matches!(
            finding.severity,
            cadmpeg_ir::report::Severity::Error | cadmpeg_ir::report::Severity::Blocking
        )),
        "validation failed for {}",
        path.display()
    );
    Some((version, supported, total))
}

fn oracle_object_count(output: &[u8]) -> usize {
    String::from_utf8_lossy(output)
        .lines()
        .filter_map(|line| {
            let suffix = line.trim().strip_prefix("ModelGeometry ")?;
            suffix.strip_suffix(':')?.parse::<usize>().ok()
        })
        .max()
        .map_or(0, |index| index + 1)
}

#[test]
#[ignore = "requires OPENNURBS_ROOT and an openNURBS example_read executable"]
fn opennurbs_object_walk_and_transfer_floor() {
    let root = PathBuf::from(std::env::var_os("OPENNURBS_ROOT").expect("OPENNURBS_ROOT"));
    let reader = root.join("example_read/example_read");
    assert!(reader.is_file(), "build openNURBS example_read first");
    let mut inputs = Vec::new();
    files(&root.join("example_files"), &mut inputs);
    assert_eq!(inputs.len(), 153, "unexpected openNURBS example corpus");

    let mut counts = BTreeMap::<u64, (usize, usize)>::new();
    for path in inputs {
        let witness = Command::new(&reader)
            .arg(&path)
            .output()
            .expect("run openNURBS example_read");
        assert!(
            witness.status.success(),
            "example_read refused {}",
            path.display()
        );
        let oracle_total = oracle_object_count(&witness.stdout);

        let Some((version, supported, total)) = decode_counts(&path) else {
            continue;
        };
        if total > 0 {
            assert_eq!(
                total,
                oracle_total,
                "object walk differs for {}",
                path.display()
            );
        }
        let entry = counts.entry(version).or_default();
        entry.0 += supported;
        entry.1 += total;
    }

    if std::env::var_os("RHINO_WITNESS_DIAGNOSTICS").is_some() {
        for (version, actual) in &counts {
            eprintln!("archive {version}: {}/{}", actual.0, actual.1);
        }
    }
    for (version, minimum_supported, expected_total) in BASELINE {
        let actual = counts.get(&version).copied().unwrap_or_default();
        assert_eq!(
            actual.1, expected_total,
            "archive {version} object-walk drift"
        );
        assert!(
            actual.0 >= minimum_supported,
            "archive {version} transfer regressed: {} < {minimum_supported}",
            actual.0
        );
    }

    let generated =
        PathBuf::from(std::env::var_os("OPENNURBS_SYNTH_DIR").expect("OPENNURBS_SYNTH_DIR"));
    for version in [50, 60, 70, 80] {
        let point_path = generated.join(format!("witness-v{version}-point.3dm"));
        let witness = Command::new(&reader)
            .arg(&point_path)
            .output()
            .expect("run example_read on synthesized witness");
        assert!(
            witness.status.success(),
            "example_read refused {}",
            point_path.display()
        );
        assert_eq!(decode_counts(&point_path), Some((version, 1, 1)));
    }

    for (version, expected_supported, expected_total) in STRUCTURED_TRANSFER {
        let path = generated.join(format!("witness-v{version}-structured.3dm"));
        let witness = Command::new(&reader)
            .arg(&path)
            .output()
            .expect("run example_read on structured synthesized witness");
        assert!(
            witness.status.success(),
            "example_read refused {}",
            path.display()
        );
        assert_eq!(oracle_object_count(&witness.stdout), expected_total);
        assert_eq!(
            decode_counts(&path),
            Some((version, expected_supported, expected_total))
        );
    }

    for version in [50, 60, 70, 80] {
        let archive_version = match version {
            50 => RhinoArchiveVersion::V5,
            60 => RhinoArchiveVersion::V6,
            70 => RhinoArchiveVersion::V7,
            80 => RhinoArchiveVersion::V8,
            _ => panic!("supported writer version table"),
        };
        let mut point_ir = cadmpeg_ir::CadIr::empty();
        point_ir
            .geometry
            .points
            .push(cadmpeg_ir::topology::Point::new(
                cadmpeg_ir::ids::PointId::mint("integration:writer:point#0")
                    .expect("identity grammar"),
                cadmpeg_ir::scalar::FinitePoint3::new(cadmpeg_ir::math::Point3::new(
                    1.25, -2.5, 3.75,
                ))
                .expect("a finite position is a point"),
                None,
            ));
        let mut bytes = Vec::new();
        crate::test_support::plan_at(archive_version, &point_ir)
            .and_then(|plan| plan.write_to(&mut bytes))
            .expect("write codec point witness");
        let path = generated.join(format!("codec-writer-v{version}-point.3dm"));
        fs::write(&path, bytes).expect("write codec point witness file");

        let witness = Command::new(&reader)
            .arg(&path)
            .output()
            .expect("run example_read on codec writer witness");
        assert!(
            witness.status.success(),
            "example_read refused {}",
            path.display()
        );
        assert_eq!(oracle_object_count(&witness.stdout), 1);
        assert_eq!(decode_counts(&path), Some((version, 1, 1)));
    }
}

#[test]
fn a_standalone_curve_and_point_state_that_their_carriers_stand_alone() {
    let point = support::object_record(1, POINT_CLASS, &support::point_payload([1.0, 2.0, 3.0]));
    let line = support::object_record(
        4,
        support::LINE_CLASS,
        &support::line_payload([0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0]),
    );
    let result = decode(support::archive_version("50", &[point, line]));
    let geometry = &result.ir().geometry;
    let independent = Some(cadmpeg_ir::SourceGeometryRole::Independent);
    let role = |source: &Option<cadmpeg_ir::SourceObjectAssociation>| {
        source.as_ref().and_then(|source| source.geometry_role)
    };
    assert_eq!(geometry.curves.len(), 1);
    assert_eq!(role(&geometry.curves[0].source_object), independent);
    assert_eq!(geometry.points.len(), 1);
    assert_eq!(role(&geometry.points[0].source_object), independent);
}
