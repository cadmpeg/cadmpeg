// SPDX-License-Identifier: Apache-2.0

use crate::design::decode::operands::work_constructions::work_plane_input_selection;
use crate::records::decal::DesignRecordHeader;
use crate::records::feature::path_features::pipe::RECIPE_GUID;
use crate::test_support::{indexed_header, lp_utf16};
use std::collections::HashMap;

const INPUT: u32 = 100;
const SELECTION: &str = "5A1BF548-241F-46FD-9FB5-E4B05126EB9D";
const IDENTITY: &str = "90055C05-546C-4EE7-B3C9-3DD922AD0C9C";

/// The entity selection `INPUT` with `identity` after the header of its
/// identity record `INPUT + 3`, closed by the header of record `next`.
fn selection(identity: &[u8], next: u32) -> Vec<u8> {
    let mut bytes = Vec::new();
    indexed_header(&mut bytes, *b"369", INPUT);
    bytes.extend_from_slice(&[0; 10]);
    bytes.push(1);
    bytes.extend_from_slice(&(INPUT + 3).to_le_bytes());
    bytes.extend_from_slice(&[0; 6]);
    bytes.extend_from_slice(&1u32.to_le_bytes());
    lp_utf16(&mut bytes, "7b3dec6f-f69c-4bfa-a537-9274f341c66e");
    lp_utf16(&mut bytes, "2b40eee7-408c-429b-9216-8b6f7e9a62c9");
    bytes.extend_from_slice(&2u32.to_le_bytes());
    bytes.extend_from_slice(&[0; 4]);
    indexed_header(&mut bytes, *b"257", INPUT);
    indexed_header(&mut bytes, *b"306", INPUT + 1);
    indexed_header(&mut bytes, *b"359", INPUT + 2);
    indexed_header(&mut bytes, *b"360", INPUT + 3);
    bytes.extend_from_slice(identity);
    indexed_header(&mut bytes, *b"400", next);
    bytes
}

/// One primary identity after the ten zero bytes of the identity record.
fn single(primary: u64) -> Vec<u8> {
    let mut identity = vec![0; 10];
    identity.extend_from_slice(&primary.to_le_bytes());
    identity
}

/// A curve identity, a primary identity, and a secondary identity.
fn expanded(primary: u64) -> Vec<u8> {
    let mut identity = vec![0; 10];
    identity.extend_from_slice(&7u64.to_le_bytes());
    identity.extend_from_slice(&primary.to_le_bytes());
    identity.extend_from_slice(&9u64.to_le_bytes());
    identity
}

fn header() -> DesignRecordHeader {
    DesignRecordHeader {
        id: format!("f3d:Design/BulkStream.dat:design-record-header#{INPUT}"),
        record_index: INPUT,
        class_tag: "369".to_owned().try_into().unwrap(),
        byte_offset: 0,
    }
}

fn types(
    selection: (&'static str, u32),
    identity: (&'static str, u32),
) -> HashMap<u64, Vec<(&'static str, u32)>> {
    HashMap::from([
        (u64::from(INPUT), vec![selection]),
        (u64::from(INPUT + 3), vec![identity]),
    ])
}

#[test]
fn a_work_plane_input_reads_the_one_identity_of_a_registered_entity_selection() {
    let bytes = selection(&single(503), INPUT + 4);
    let read = work_plane_input_selection(&bytes, &types((SELECTION, 1), (IDENTITY, 0)), &header())
        .expect("a registered single-identity selection");
    assert_eq!(read.record_index, INPUT);
    assert_eq!(read.primary_identity, 503);
    let offset = usize::try_from(read.primary_identity_offset).unwrap();
    assert_eq!(bytes[offset..offset + 8], 503u64.to_le_bytes());
}

#[test]
fn a_work_plane_input_refuses_another_registration_identity_or_end() {
    let single_bytes = selection(&single(503), INPUT + 4);
    for (bytes, types) in [
        (single_bytes.clone(), types((SELECTION, 2), (IDENTITY, 0))),
        (single_bytes.clone(), types((RECIPE_GUID, 1), (IDENTITY, 0))),
        (single_bytes.clone(), types((SELECTION, 1), (IDENTITY, 1))),
        (single_bytes.clone(), types((SELECTION, 1), (SELECTION, 0))),
        (
            single_bytes.clone(),
            HashMap::from([(u64::from(INPUT), vec![(SELECTION, 1)])]),
        ),
        (
            single_bytes.clone(),
            HashMap::from([
                (u64::from(INPUT), vec![(SELECTION, 1)]),
                (u64::from(INPUT + 3), vec![(RECIPE_GUID, 3), (IDENTITY, 0)]),
            ]),
        ),
        (
            single_bytes,
            HashMap::from([
                (u64::from(INPUT), vec![(SELECTION, 1), (SELECTION, 1)]),
                (u64::from(INPUT + 3), vec![(IDENTITY, 0)]),
            ]),
        ),
        (
            selection(&expanded(503), INPUT + 4),
            types((SELECTION, 1), (IDENTITY, 0)),
        ),
        (
            selection(&single(503), INPUT + 5),
            types((SELECTION, 1), (IDENTITY, 0)),
        ),
    ] {
        assert!(work_plane_input_selection(&bytes, &types, &header()).is_none());
    }
}
