// SPDX-License-Identifier: Apache-2.0
//! Object-attributes class-userdata admission and retention contracts.

use super::{assert_point_and_retention, assert_valid, decode_object, object_presentation};
use crate::chunks::ArchiveVersion;
use crate::test_support::test_archive as support;
use crate::wire::Uuid;

const PER_OBJECT_APPLICATION: [u8; 16] = [
    0xc8, 0xcd, 0xa5, 0x97, 0xd9, 0x57, 0x46, 0x25, 0xa4, 0xb3, 0xa0, 0xb5, 0x10, 0xfc, 0x30, 0xd4,
];

fn object_record(archive: ArchiveVersion, userdata: &[u8], attributes: &[u8]) -> Vec<u8> {
    crate::test_support::test_dump::object_record_with_attribute_userdata(
        archive,
        1,
        crate::test_support::test_dump::POINT_CLASS,
        &support::point_payload([1.25, -2.5, 3.75]),
        attributes,
        userdata,
    )
}

fn userdata(archive: ArchiveVersion, payload: &[u8]) -> Vec<u8> {
    crate::test_support::test_dump::class_userdata_v2_with_direct_payload(
        archive,
        crate::objects::PER_OBJECT_MESH_PARAMETERS_USERDATA.to_wire(),
        Uuid::from_canonical(PER_OBJECT_APPLICATION).to_wire(),
        50,
        202_608_010,
        payload,
    )
}

fn obsolete_custom_mesh_userdata(archive: ArchiveVersion, payload: &[u8]) -> Vec<u8> {
    crate::test_support::test_dump::class_userdata_v2_with_direct_payload(
        archive,
        crate::objects::OBSOLETE_CUSTOM_MESH_USERDATA.to_wire(),
        [0; 16],
        50,
        2_348_836_140,
        payload,
    )
}

fn obsolete_custom_mesh_payload(archive: ArchiveVersion) -> Vec<u8> {
    [
        37_i32.to_le_bytes().as_slice(),
        [1].as_slice(),
        crate::test_support::test_dump::mesh_parameters(archive).as_slice(),
        [0xde, 0xad].as_slice(),
    ]
    .concat()
}

fn current_payload(archive: ArchiveVersion) -> Vec<u8> {
    let inner = crate::test_support::test_dump::crc_chunk(
        archive,
        0x4000_8000,
        &crate::test_support::test_dump::mesh_parameters(archive),
    );
    let mut body = [
        1_i32.to_le_bytes().as_slice(),
        0_i32.to_le_bytes().as_slice(),
    ]
    .concat();
    body.extend(inner);
    body.extend([0xde, 0xad]);
    crate::test_support::test_dump::crc_chunk(archive, 0x4000_8000, &body)
}

fn future_payload(archive: ArchiveVersion) -> Vec<u8> {
    crate::test_support::test_dump::crc_chunk(
        archive,
        0x4000_8000,
        &[
            2_i32.to_le_bytes().as_slice(),
            0_i32.to_le_bytes().as_slice(),
            [0xde, 0xad].as_slice(),
        ]
        .concat(),
    )
}

fn malformed_payload(archive: ArchiveVersion) -> Vec<u8> {
    let inner = crate::test_support::test_dump::short_chunk(archive, 0x4000_8000, 0);
    crate::test_support::test_dump::crc_chunk(
        archive,
        0x4000_8000,
        &[
            1_i32.to_le_bytes().as_slice(),
            0_i32.to_le_bytes().as_slice(),
            inner.as_slice(),
        ]
        .concat(),
    )
}

#[test]
fn current_per_object_mesh_userdata_reaches_object_presentation() {
    let archive = ArchiveVersion::V5;
    let attributes = crate::test_support::test_dump::tagged_attributes(&[], 0);
    let userdata = userdata(archive, &current_payload(archive));
    let record = object_record(archive, &userdata, &attributes);
    let result = decode_object(202_608_010, &record);

    assert_point_and_retention(&result, &record);
    let mesh = object_presentation(&result)
        .field("custom_render_mesh")
        .expect("current per-object mesh settings");
    assert_eq!(mesh["version"], cadmpeg_core::json!([1, 5]));
    assert_eq!(mesh["compute_curvature"], cadmpeg_core::json!(false));
    assert_eq!(mesh["custom_settings"], cadmpeg_core::json!(true));
    assert_valid(&result);
}

#[test]
fn future_per_object_mesh_userdata_keeps_point_and_attributes() {
    let archive = ArchiveVersion::V5;
    let attributes = crate::test_support::test_dump::tagged_attributes(&[], 0);
    let userdata = userdata(archive, &future_payload(archive));
    let record = object_record(archive, &userdata, &attributes);
    let result = decode_object(202_608_010, &record);

    assert_point_and_retention(&result, &record);
    assert!(object_presentation(&result)
        .field("custom_render_mesh")
        .is_none());
    assert!(result.report().losses.iter().any(|loss| {
        loss.message.contains("per-object mesh userdata") && loss.message.contains("unsupported")
    }));
    assert_valid(&result);
}

#[test]
fn malformed_per_object_mesh_userdata_keeps_point_and_attributes() {
    let archive = ArchiveVersion::V5;
    let attributes = crate::test_support::test_dump::tagged_attributes(&[], 0);
    let userdata = userdata(archive, &malformed_payload(archive));
    let record = object_record(archive, &userdata, &attributes);
    let result = decode_object(202_608_010, &record);

    assert_point_and_retention(&result, &record);
    assert!(object_presentation(&result)
        .field("custom_render_mesh")
        .is_none());
    assert!(result.report().losses.iter().any(|loss| {
        loss.message.contains("per-object mesh userdata") && loss.message.contains("dropped")
    }));
    assert_valid(&result);
}

#[test]
fn obsolete_custom_mesh_userdata_reaches_object_presentation() {
    let archive = ArchiveVersion::V5;
    let attributes = crate::test_support::test_dump::tagged_attributes(&[], 0);
    let userdata = obsolete_custom_mesh_userdata(archive, &obsolete_custom_mesh_payload(archive));
    let record = object_record(archive, &userdata, &attributes);
    let result = decode_object(2_348_836_140, &record);

    assert_point_and_retention(&result, &record);
    let mesh = object_presentation(&result)
        .field("custom_render_mesh")
        .expect("obsolete custom mesh settings");
    assert_eq!(mesh["version"], cadmpeg_core::json!([1, 5]));
    assert_eq!(mesh["custom_settings"], cadmpeg_core::json!(true));
    assert_eq!(mesh["custom_settings_enabled"], cadmpeg_core::json!(true));
    assert_eq!(mesh["compute_curvature"], cadmpeg_core::json!(false));
    assert_valid(&result);
}

#[test]
fn malformed_obsolete_custom_mesh_userdata_keeps_point_and_attributes() {
    let archive = ArchiveVersion::V5;
    let attributes = crate::test_support::test_dump::tagged_attributes(&[], 0);
    let userdata = obsolete_custom_mesh_userdata(archive, &[7, 2]);
    let record = object_record(archive, &userdata, &attributes);
    let result = decode_object(2_348_836_140, &record);

    assert_point_and_retention(&result, &record);
    assert!(object_presentation(&result)
        .field("custom_render_mesh")
        .is_none());
    assert!(result.report().losses.iter().any(|loss| {
        loss.message.contains("obsolete custom mesh userdata") && loss.message.contains("dropped")
    }));
    assert_valid(&result);
}
