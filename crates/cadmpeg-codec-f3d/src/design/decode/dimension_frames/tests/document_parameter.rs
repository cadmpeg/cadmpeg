// SPDX-License-Identifier: Apache-2.0

use super::{push_genesis_block, push_reference};
use crate::design::test_support::parameter_record;
use crate::records::entity_header::{DesignEntityHeader, DesignEntityRegistration};
use crate::records::parameters::{
    DesignParameter, DesignParameterCompanion, DesignParameterOwner, DesignParameterOwnerWire,
};
use crate::records::references::DesignClassTag;

const STREAM: &str = "FusionAssetName[Active]/Design1/BulkStream.dat";
const META: &str = "FusionAssetName[Active]/Design1/MetaStream.dat";
const OWNER: u32 = 70;
const SKETCH_ENTITY: u32 = 201;

fn parameter(owner: Option<u32>, source_kind: &str, byte_offset: u64) -> DesignParameter {
    crate::design::decode::parameters::parse_design_parameter(&parameter_record(
        owner,
        "1 mm",
        source_kind,
        Some("mm"),
        "p",
        0.1,
    ))
    .unwrap()
    .expect("generated parameter")
    .into_record(STREAM, byte_offset)
    .expect("located parameter")
}

fn annotation_frame(bytes: &mut Vec<u8>) {
    annotation_frame_with_null_slot(bytes, 0);
}

/// A one-operand annotation frame whose null operand stores `null_slot`.
fn annotation_frame_with_null_slot(bytes: &mut Vec<u8>, null_slot: u32) {
    crate::test_support::indexed_header(bytes, *b"298", 388);
    bytes.extend_from_slice(&[0; 8]);
    bytes.push(1);
    bytes.extend_from_slice(&1u32.to_le_bytes());
    bytes.push(1);
    bytes.extend_from_slice(&null_slot.to_le_bytes());
    bytes.extend_from_slice(&[0; 6]);
    bytes.extend_from_slice(&6u32.to_le_bytes());
    push_genesis_block(bytes, 0x202);
    bytes.extend_from_slice(&[0xaa, 0xbb, 0xcc]);
    push_reference(bytes, OWNER);
    bytes.extend_from_slice(&[0; 6]);
    bytes.extend_from_slice(&0u32.to_le_bytes());
    bytes.extend_from_slice(&[0; 4]);
    let paired = bytes.len();
    crate::test_support::indexed_header(bytes, *b"287", 388);
    bytes.extend_from_slice(&[0; 8]);
    push_reference(bytes, SKETCH_ENTITY);
    bytes.extend_from_slice(&[0; 6]);
    bytes.resize(paired + 59, 0);
}

#[test]
fn annotated_dimension_frame_after_a_document_parameter_is_read() {
    use std::io::{Cursor, Write};

    let mut bytes = parameter_record(None, "1 mm", "User Parameter", Some("mm"), "p", 0.1);
    let frame_offset = u64::try_from(bytes.len()).unwrap();
    annotation_frame(&mut bytes);
    let owner_offset = u64::try_from(bytes.len()).unwrap();
    bytes.resize(bytes.len() + 64, 0);

    let mut document = parameter(None, "User Parameter", 0);
    document.record_index = 5;
    let dimension = parameter(Some(OWNER), "Linear Dimension-2", owner_offset + 10);
    let owner = DesignParameterOwner::from_parts(DesignParameterOwnerWire {
        id: crate::ids::native_design_parameter_owner_id(STREAM, owner_offset),
        byte_offset: owner_offset,
        frame_length: 104,
        class_tag: DesignClassTag::try_from("447".to_owned()).unwrap(),
        record_index: OWNER,
        scope_record_index: 9,
        local_ordinal: 0,
        evaluated_value: cadmpeg_ir::scalar::FiniteReal::try_from(0.1).unwrap(),
        evaluated_value_offset: owner_offset + 40,
        parameter_record_index: dimension.record_index,
        owned_ordinal: 0,
        variant: Some(0),
        companion_record_index: 72,
    })
    .unwrap();
    let companion = DesignParameterCompanion::unbound(
        format!(
            "{}:parameter-companion#72",
            crate::ids::native_scope(STREAM)
        ),
        owner_offset + 20,
        DesignClassTag::try_from("408".to_owned()).unwrap(),
        72,
        OWNER,
        std::num::NonZeroU64::MIN,
        owner_offset + 30,
    );
    let entity = DesignEntityHeader {
        id: format!(
            "{}:entity#{SKETCH_ENTITY}",
            crate::ids::native_scope(STREAM)
        ),
        byte_offset: 0,
        entity_id: crate::records::identity::DesignEntityId::try_from(format!("0_{SKETCH_ENTITY}"))
            .unwrap(),
        class_tag: DesignClassTag::try_from("269".to_owned()).unwrap(),
        optional_slot_present: false,
        registration: DesignEntityRegistration::new(
            Some(crate::records::entity_header::DESIGN_MODULE_SKETCH.to_owned()),
            None,
            crate::records::identity::ReferenceRun::unlocated(Vec::new()),
        )
        .unwrap(),
    };

    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let stored = crate::zip_write::file_options(zip::CompressionMethod::Stored);
    crate::test_support::manifest_fixture::write_synthetic_manifests(&mut zip, stored);
    zip.start_file(STREAM, stored).unwrap();
    zip.write_all(&bytes).unwrap();
    let archive = zip.finish().unwrap().into_inner();
    crate::test_support::zip_fixture::with_scan(&archive, |scan| {
        let owners = [owner];
        let companions = [companion];
        let entities = [entity];
        let header = |stream: &str| crate::records::decal::DesignRecordHeader {
            id: format!("{}:record#{}", crate::ids::native_scope(stream), OWNER + 1),
            record_index: OWNER + 1,
            class_tag: DesignClassTag::try_from("447".to_owned()).unwrap(),
            byte_offset: owner_offset + 60,
        };
        let stored_owner = [header(STREAM)];
        let foreign_owner = [header("FusionAssetName[Active]/Design2/BulkStream.dat")];
        let decode_with =
            |parameters: &[DesignParameter],
             headers: &[crate::records::decal::DesignRecordHeader]| {
                let inputs = super::super::DimensionDecodeInputs {
                    scan,
                    placements: &[],
                    parameters,
                    owners: &owners,
                    companions: &companions,
                    scopes: &[],
                    headers,
                    points: &[],
                    curves: &[],
                };
                super::super::decode_dimension_annotation_frames(&inputs, &entities).unwrap()
            };
        let decode = |parameters: &[DesignParameter]| decode_with(parameters, &[]);
        let frames = decode(&[document, dimension.clone()]);
        let [frame] = frames.as_slice() else {
            panic!("expected the frame after the document parameter");
        };
        assert_eq!(frame.byte_offset(), frame_offset);
        assert_eq!(frame.companion_record_index, None);
        assert_eq!(frame.governing_owner_record_index, OWNER);
        assert_eq!(frame.governing_companion_record_index, 72);

        let mut ownerless = parameter(Some(OWNER + 1), "Linear Dimension-2", 0);
        ownerless.record_index = 5;
        let frames = decode(&[ownerless.clone(), dimension.clone()]);
        let [frame] = frames.as_slice() else {
            panic!("expected the frame after the parameter without an owner frame");
        };
        assert_eq!(frame.byte_offset(), frame_offset);
        assert_eq!(frame.governing_owner_record_index, OWNER);
        assert_eq!(
            decode_with(&[ownerless.clone(), dimension.clone()], &foreign_owner).len(),
            1
        );
        assert!(decode_with(&[ownerless, dimension.clone()], &stored_owner).is_empty());

        let mut owned = parameter(Some(OWNER), "Linear Dimension-2", 0);
        owned.record_index = 5;
        assert!(decode(&[owned, dimension.clone()]).is_empty());
        assert!(decode(&[dimension]).is_empty());
    });
}

/// Decodes the annotation frames of one stream that holds a document parameter,
/// a frame whose null operand stores `null_slot`, and the dimension that owns
/// the frame, beside a `MetaStream` that registers `AssetSettings` at
/// `registered`.
fn decode_with_registration(null_slot: u32, registered: Option<u64>) -> usize {
    use std::io::{Cursor, Write};

    let mut bytes = parameter_record(None, "1 mm", "User Parameter", Some("mm"), "p", 0.1);
    annotation_frame_with_null_slot(&mut bytes, null_slot);
    let owner_offset = u64::try_from(bytes.len()).unwrap();
    bytes.resize(bytes.len() + 64, 0);

    let mut document = parameter(None, "User Parameter", 0);
    document.record_index = 5;
    let dimension = parameter(Some(OWNER), "Linear Dimension-2", owner_offset + 10);
    let owner = DesignParameterOwner::from_parts(DesignParameterOwnerWire {
        id: crate::ids::native_design_parameter_owner_id(STREAM, owner_offset),
        byte_offset: owner_offset,
        frame_length: 104,
        class_tag: DesignClassTag::try_from("447".to_owned()).unwrap(),
        record_index: OWNER,
        scope_record_index: 9,
        local_ordinal: 0,
        evaluated_value: cadmpeg_ir::scalar::FiniteReal::try_from(0.1).unwrap(),
        evaluated_value_offset: owner_offset + 40,
        parameter_record_index: dimension.record_index,
        owned_ordinal: 0,
        variant: Some(0),
        companion_record_index: 72,
    })
    .unwrap();
    let companion = DesignParameterCompanion::unbound(
        format!(
            "{}:parameter-companion#72",
            crate::ids::native_scope(STREAM)
        ),
        owner_offset + 20,
        DesignClassTag::try_from("408".to_owned()).unwrap(),
        72,
        OWNER,
        std::num::NonZeroU64::MIN,
        owner_offset + 30,
    );
    let entity = DesignEntityHeader {
        id: format!(
            "{}:entity#{SKETCH_ENTITY}",
            crate::ids::native_scope(STREAM)
        ),
        byte_offset: 0,
        entity_id: crate::records::identity::DesignEntityId::try_from(format!("0_{SKETCH_ENTITY}"))
            .unwrap(),
        class_tag: DesignClassTag::try_from("269".to_owned()).unwrap(),
        optional_slot_present: false,
        registration: DesignEntityRegistration::new(
            Some(crate::records::entity_header::DESIGN_MODULE_SKETCH.to_owned()),
            None,
            crate::records::identity::ReferenceRun::unlocated(Vec::new()),
        )
        .unwrap(),
    };

    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let stored = crate::zip_write::file_options(zip::CompressionMethod::Stored);
    crate::test_support::manifest_fixture::write_synthetic_manifests(&mut zip, stored);
    zip.start_file(STREAM, stored).unwrap();
    zip.write_all(&bytes).unwrap();
    if let Some(record) = registered {
        zip.start_file(META, stored).unwrap();
        zip.write_all(&crate::test_support::streams_fixture::design_metastream(&[
            (
                crate::design::decode::meta::ASSET_SETTINGS_TYPE_GUID,
                "",
                18,
                "CommonData",
                &[record],
            ),
        ]))
        .unwrap();
    }
    let archive = zip.finish().unwrap().into_inner();
    crate::test_support::zip_fixture::with_scan(&archive, |scan| {
        let inputs = super::super::DimensionDecodeInputs {
            scan,
            placements: &[],
            parameters: &[document, dimension],
            owners: &[owner],
            companions: &[companion],
            scopes: &[],
            headers: &[],
            points: &[],
            curves: &[],
        };
        super::super::decode_dimension_annotation_frames(&inputs, &[entity])
            .unwrap()
            .len()
    })
}

#[test]
fn the_stream_registration_names_the_null_locus_of_an_annotation_frame() {
    assert_eq!(decode_with_registration(0, None), 1);
    assert_eq!(decode_with_registration(4, Some(4)), 1);
    assert_eq!(decode_with_registration(4, None), 0);
    assert_eq!(decode_with_registration(4, Some(5)), 0);
}
