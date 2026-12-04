// SPDX-License-Identifier: Apache-2.0

use crate::design::decode::scopes::{occurrence_transfer, parameter_scope};
use crate::design::decode::sketch::IndexedRecordOffsets;
use crate::records::feature::assembly_features::OCCURRENCE_PLACEMENT_TYPE_GUID;
use crate::records::feature::occurrence_transfer::{COMPONENT_TYPE, CONTEXT_TYPE, OWNER_TYPE};
use crate::records::feature::scope::DesignParameterScope;

fn header(bytes: &mut Vec<u8>, index: u32) {
    bytes.extend_from_slice(&3u32.to_le_bytes());
    bytes.extend_from_slice(b"333");
    bytes.extend_from_slice(&index.to_le_bytes());
}

fn reference(bytes: &mut Vec<u8>, index: u32) {
    bytes.push(1);
    bytes.extend_from_slice(&u64::from(index).to_le_bytes());
    bytes.extend_from_slice(&[0; 2]);
}

pub(crate) fn scope(identity: bool, shift: usize) -> DesignParameterScope {
    let mut bytes = Vec::new();
    header(&mut bytes, 3);
    header(&mut bytes, 6);
    reference(&mut bytes, 8);
    reference(&mut bytes, 90);
    header(&mut bytes, 6);
    bytes.extend_from_slice(&[0; 8]);
    reference(&mut bytes, 3);
    header(&mut bytes, 8);
    header(&mut bytes, 11);
    header(&mut bytes, 10);
    bytes.extend_from_slice(&[0; 8]);
    bytes.push(1);
    bytes.extend_from_slice(&1u32.to_le_bytes());
    reference(&mut bytes, 11);
    header(&mut bytes, 14);
    bytes.extend_from_slice(&[0; 10]);
    reference(&mut bytes, 10);
    bytes.extend_from_slice(&[0; 2]);
    reference(&mut bytes, 99);
    bytes.push(0);
    reference(&mut bytes, 21);
    header(&mut bytes, 14);
    bytes.extend_from_slice(&[0; 8]);
    reference(&mut bytes, 8);
    let start = bytes.len();
    header(&mut bytes, 21);
    if shift == 4 {
        bytes.extend_from_slice(&[0; 9]);
        bytes.push(1);
        bytes.extend_from_slice(&[0; 4]);
    } else {
        bytes.extend_from_slice(&[0; 10]);
    }
    reference(&mut bytes, 13);
    reference(&mut bytes, 22);
    bytes.push(1);
    reference(&mut bytes, 23);
    bytes.extend_from_slice(&[0; 4]);
    reference(&mut bytes, 14);
    bytes.extend_from_slice(&[1, u8::from(identity)]);
    assert_eq!(bytes.len() - start, 72 + shift);
    if !identity {
        let rows: [[f64; 4]; 4] = [
            [1.0, 0.0, 0.0, 3.0],
            [0.0, 1.0, 0.0, -2.0],
            [0.0, 0.0, 1.0, 5.0],
            [0.0, 0.0, 0.0, 1.0],
        ];
        for value in rows.into_iter().flatten() {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
    }
    super::lp_utf16(&mut bytes, "11111111-2222-3333-4444-555555555555");
    bytes.extend_from_slice(&[0; 3]);
    bytes.extend_from_slice(&1u32.to_le_bytes());
    reference(&mut bytes, 14);
    bytes.extend_from_slice(&u32::MAX.to_le_bytes());
    super::lp_utf16(&mut bytes, "CutPaste");
    let ordinal = bytes.len();
    bytes.resize(ordinal + 76, 0);
    bytes[ordinal..ordinal + 4].copy_from_slice(&1u32.to_le_bytes());
    assert_eq!(
        bytes.len() - start,
        if identity { 266 } else { 394 } + shift
    );
    header(&mut bytes, 21);
    let records = IndexedRecordOffsets::build(&bytes);
    let mut scope = parameter_scope::parse_parameter_scope(
        &bytes,
        &records,
        21,
        &"333".to_owned().try_into().unwrap(),
        u64::try_from(start).unwrap(),
    )
    .unwrap()
    .unwrap();
    scope.id = format!("f3d:Design/BulkStream.dat:design-parameter-scope#{start}");
    let types = [
        (10, (OCCURRENCE_PLACEMENT_TYPE_GUID, 0)),
        (11, (COMPONENT_TYPE, 0)),
        (3, (COMPONENT_TYPE, 0)),
        (6, (CONTEXT_TYPE, 0)),
        (8, (OWNER_TYPE, 0)),
    ]
    .into_iter()
    .collect();
    scope.occurrence_transfer_intent =
        occurrence_transfer::occurrence_transfer_intent(&bytes, &records, &scope, &types);
    scope
}
