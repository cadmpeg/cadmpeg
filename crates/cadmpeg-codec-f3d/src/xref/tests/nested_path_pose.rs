// SPDX-License-Identifier: Apache-2.0
//! Design streams whose component paths name an occurrence several placements
//! inside an external occurrence.

use std::io::Cursor;

use cadmpeg_core::decode::u64_from_index;
use cadmpeg_f3d_native::records::body_ownership::COMPONENT_GUID;
use cadmpeg_ir::codec::{Codec, DecodeOptions};

use super::super::{operation_pose, COMPONENT_PATH_TYPE_GUID, OCCURRENCE_PLACEMENT_TYPE_GUID};
use super::{document_with_streams, occurrence_record_with_serializer_magic};
use crate::loss::F3dLossCode;
use crate::test_support::native_fixture::f3d_native;
use crate::test_support::path_carrier::{
    carrier_record, carrier_record_closed_by, element, single_closing_reference,
};
use crate::test_support::streams_fixture::design_metastream_with_records;
use crate::test_support::{inline_typed_cross_document_reference, local_reference};
use crate::F3dCodec;

const ROLE: &str = "aaaabbbb-cccc-dddd-eeee-ffff00001111";
const INNER_ROLE: &str = "bbbbcccc-dddd-eeee-ffff-000011112222";

/// The carrier `record` whose path goes from the local `placement` through the
/// contained placements 496 and 497, with the identity pose.
fn carrier(record: u64, placement: u64) -> Vec<u8> {
    let path = [
        local_reference(placement),
        inline_typed_cross_document_reference(496, OCCURRENCE_PLACEMENT_TYPE_GUID, ROLE),
        inline_typed_cross_document_reference(497, OCCURRENCE_PLACEMENT_TYPE_GUID, INNER_ROLE),
    ];
    let component = inline_typed_cross_document_reference(152, COMPONENT_GUID, INNER_ROLE);
    let elements = path
        .iter()
        .chain([&component])
        .map(|reference| element(reference.clone(), 0))
        .collect::<Vec<_>>();
    let mut chain = 3_u32.to_le_bytes().to_vec();
    chain.extend(path.concat());
    carrier_record_closed_by(
        b"257",
        record,
        &elements,
        None,
        &chain,
        &[component, local_reference(3)],
    )
}

/// A document that places one external occurrence with record 10 and stores a
/// carrier whose path starts at the record `named`.
fn document(named: u64) -> Vec<u8> {
    let mut bulk = occurrence_record_with_serializer_magic(
        ROLE,
        10,
        &[1],
        None,
        Some(crate::metastream::MODERN_SERIALIZER_MAGIC),
    );
    bulk[4..7].copy_from_slice(b"256");
    let carrier_at = u64_from_index(bulk.len());
    bulk.extend(carrier(11, named));
    let meta = design_metastream_with_records(
        &[
            (OCCURRENCE_PLACEMENT_TYPE_GUID, "", 2, "Component", &[10]),
            (COMPONENT_PATH_TYPE_GUID, "", 0, "CommonData", &[11]),
        ],
        &[(10, 0), (11, carrier_at)],
    );
    document_with_streams(ROLE, &meta, &bulk)
}

#[test]
fn a_nested_path_from_no_placement_of_the_document_is_reported() {
    for (named, retained, reported) in [(10, 1, 0), (99, 0, 1)] {
        let decoded = F3dCodec
            .decode(&mut Cursor::new(document(named)), &DecodeOptions::default())
            .expect("synthetic XRef archive");
        let native = f3d_native(decoded.ir());
        assert_eq!(
            native.xref_references[0].nested_contained_poses.len(),
            retained,
            "{named}"
        );
        assert_eq!(
            decoded
                .report()
                .losses
                .iter()
                .filter(|loss| loss.code == F3dLossCode::XrefContainedPoseNative.kind())
                .count(),
            reported,
            "{named}"
        );
    }
}

/// The operation table 12 of placement 10, whose only entry is the identity
/// pose of operation 30.
fn operation_table() -> Vec<u8> {
    let mut table = 3_u32.to_le_bytes().to_vec();
    table.extend(b"258");
    table.extend(12_u64.to_le_bytes());
    table.extend(0_u32.to_le_bytes());
    table.extend([0; 6]);
    table.extend(0_u32.to_le_bytes());
    table.extend(1_u32.to_le_bytes());
    table.extend(local_reference(10));
    table.extend(local_reference(3));
    table.extend(0_u32.to_le_bytes());
    table.extend(1_u32.to_le_bytes());
    table.extend([1, 0]);
    table.extend(local_reference(30));
    table.push(1);
    table
}

/// Placement 10 has the own record 11 and the operation table 12. The path
/// carrier is written before or after operation 30, and no contained record
/// states the first placement of its path.
#[test]
fn a_decoded_path_after_the_last_operation_of_its_insertion_is_superseded() {
    for (record, superseded) in [(20, false), (40, true)] {
        let mut bulk = occurrence_record_with_serializer_magic(
            ROLE,
            10,
            &[1],
            None,
            Some(crate::metastream::MODERN_SERIALIZER_MAGIC),
        );
        bulk[4..7].copy_from_slice(b"256");
        let own = carrier_record(
            b"257",
            11,
            &[
                element(
                    inline_typed_cross_document_reference(152, COMPONENT_GUID, ROLE),
                    0,
                ),
                element(local_reference(10), 0),
            ],
            None,
            &single_closing_reference(10, false),
        );
        let mut index = vec![(10, 0)];
        for (entity, bytes) in [
            (11, own),
            (12, operation_table()),
            (record, carrier(record, 10)),
        ] {
            index.push((entity, u64_from_index(bulk.len())));
            bulk.extend(bytes);
        }
        let meta = design_metastream_with_records(
            &[
                (OCCURRENCE_PLACEMENT_TYPE_GUID, "", 2, "Component", &[10]),
                (COMPONENT_PATH_TYPE_GUID, "", 0, "CommonData", &[11, record]),
                (operation_pose::TYPE_GUID, "", 1, "Fusion", &[12]),
            ],
            &index,
        );
        let decoded = F3dCodec
            .decode(
                &mut Cursor::new(document_with_streams(ROLE, &meta, &bulk)),
                &DecodeOptions::default(),
            )
            .expect("synthetic XRef archive");
        let native = f3d_native(decoded.ir());
        let [reference] = native.xref_references.as_slice() else {
            panic!("{:?}", native.xref_references);
        };
        let current = reference.current_pose.as_ref().expect("own record");
        assert_eq!(current.last_operation_record_index, Some(30), "{record}");
        let [pose] = reference.nested_contained_poses.as_slice() else {
            panic!("{:?}", reference.nested_contained_poses);
        };
        assert_eq!(pose.carrier_record_index, record);
        assert_eq!(pose.superseded, superseded, "{record}");
        assert!(crate::xref::contained_poses_match(reference), "{record}");
    }
}
