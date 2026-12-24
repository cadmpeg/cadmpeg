// SPDX-License-Identifier: Apache-2.0

use crate::design::decode::scopes::{occurrence_transfer, parameter_scope};
use crate::metastream::IndexedRecordOffsets;
use crate::records::feature::assembly_features::OCCURRENCE_PLACEMENT_TYPE_GUID;
use crate::records::feature::occurrence_transfer::{COMPONENT_TYPE, CONTEXT_TYPE, OWNER_TYPE};
use crate::records::feature::scope::DesignParameterScope;

fn header(bytes: &mut Vec<u8>, index: u32) {
    bytes.extend_from_slice(&3u32.to_le_bytes());
    bytes.extend_from_slice(b"333");
    bytes.extend_from_slice(&index.to_le_bytes());
}

fn reference(bytes: &mut Vec<u8>, index: u32, typed: bool) {
    bytes.push(1);
    bytes.extend_from_slice(&u64::from(index).to_le_bytes());
    if typed {
        let guid = match index {
            3 | 11 => COMPONENT_TYPE,
            6 => CONTEXT_TYPE,
            8 => OWNER_TYPE,
            10 => OCCURRENCE_PLACEMENT_TYPE_GUID,
            13 => "D3DC9613-9714-4DBE-99C4-0A76DB3327F1",
            14 => "2D6E13A1-BBEF-4FB3-9277-00D99F634136",
            21 => "D57B1A22-9D5A-4D7D-A909-E08C579612CA",
            22 | 23 => "2E3AC990-483D-4A55-8662-C064B976A957",
            _ => "6CCF41D5-40BE-48ED-A834-18F3EAED6C57",
        };
        bytes.extend_from_slice(&36u32.to_le_bytes());
        bytes.extend_from_slice(guid.as_bytes());
    }
    bytes.extend_from_slice(&[0; 2]);
}

pub(crate) fn scope(identity: bool, shift: usize) -> DesignParameterScope {
    scope_with_references(identity, shift, false)
}

pub(crate) fn scope_with_references(
    identity: bool,
    shift: usize,
    typed: bool,
) -> DesignParameterScope {
    fixture(identity, shift, typed, false)
}

pub(crate) fn scope_with_source_world() -> DesignParameterScope {
    fixture(false, 0, false, true)
}

fn fixture(identity: bool, shift: usize, typed: bool, source_world: bool) -> DesignParameterScope {
    let mut bytes = Vec::new();
    header(&mut bytes, 3);
    header(&mut bytes, 6);
    reference(&mut bytes, 8, typed);
    reference(&mut bytes, 90, typed);
    header(&mut bytes, 6);
    bytes.extend_from_slice(&[0; 8]);
    reference(&mut bytes, 3, typed);
    header(&mut bytes, 8);
    header(&mut bytes, 11);
    header(&mut bytes, 10);
    bytes.extend_from_slice(&[0; 8]);
    bytes.push(1);
    bytes.extend_from_slice(&1u32.to_le_bytes());
    reference(&mut bytes, 11, typed);
    header(&mut bytes, 14);
    bytes.extend_from_slice(&[0; 10]);
    reference(&mut bytes, 10, typed);
    if source_world {
        bytes.push(1);
    }
    bytes.extend_from_slice(&[0; 2]);
    reference(&mut bytes, 99, typed);
    bytes.push(0);
    reference(&mut bytes, 21, typed);
    header(&mut bytes, 14);
    bytes.extend_from_slice(&[0; 8]);
    reference(&mut bytes, 8, typed);
    let start = bytes.len();
    header(&mut bytes, 21);
    if shift == 4 {
        bytes.extend_from_slice(&[0; 9]);
        bytes.push(1);
        bytes.extend_from_slice(&[0; 4]);
    } else {
        bytes.extend_from_slice(&[0; 10]);
    }
    reference(&mut bytes, 13, typed);
    reference(&mut bytes, 22, typed);
    bytes.push(1);
    reference(&mut bytes, 23, typed);
    bytes.extend_from_slice(&[0; 4]);
    reference(&mut bytes, 14, typed);
    bytes.extend_from_slice(&[1, u8::from(identity)]);
    assert_eq!(
        bytes.len() - start,
        72 + shift + if typed { 160 } else { 0 }
    );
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
    reference(&mut bytes, 14, typed);
    bytes.extend_from_slice(&u32::MAX.to_le_bytes());
    super::lp_utf16(&mut bytes, "CutPaste");
    let ordinal = bytes.len();
    bytes.resize(ordinal + if typed { 196 } else { 76 }, 0);
    bytes[ordinal..ordinal + 4].copy_from_slice(&1u32.to_le_bytes());
    if typed {
        use crate::layout::typed_reference_parameter_scope_tail as tail;
        let mut field = Vec::new();
        reference(&mut field, 99, true);
        for offset in [
            tail::FIRST_REFERENCE,
            tail::SECOND_REFERENCE,
            tail::THIRD_REFERENCE,
        ] {
            bytes[ordinal + offset..ordinal + offset + field.len()].copy_from_slice(&field);
        }
    }
    assert_eq!(
        bytes.len() - start,
        (if identity { 266 } else { 394 }) + shift + if typed { 320 } else { 0 }
    );
    header(&mut bytes, 21);
    if source_world {
        use crate::layout::assembly_wide_operand_path_locator as wide;
        let locator = bytes.len();
        header(&mut bytes, 22);
        bytes.extend_from_slice(&[0; 28]);
        bytes.extend_from_slice(&3u32.to_le_bytes());
        bytes.extend_from_slice(&[0; 13]);
        reference(&mut bytes, 40, false);
        bytes.push(0);
        assert_eq!(bytes.len() - locator, wide::TRANSFORM);
        let rows: [[f64; 4]; 4] = [
            [1.0, 0.0, 0.0, 5.0],
            [0.0, 0.0, -1.0, -1.0],
            [0.0, 1.0, 0.0, -1.0],
            [0.0, 0.0, 0.0, 1.0],
        ];
        for value in rows.into_iter().flatten() {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        bytes.push(0);
        reference(&mut bytes, 21, false);
        reference(&mut bytes, 41, false);
        bytes.extend_from_slice(&[0; 6]);
        assert_eq!(bytes.len() - locator, 225);
        header(&mut bytes, 40);
    }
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
    let mut types = [
        (10, (OCCURRENCE_PLACEMENT_TYPE_GUID, 0)),
        (11, (COMPONENT_TYPE, 0)),
        (3, (COMPONENT_TYPE, 0)),
        (6, (CONTEXT_TYPE, 0)),
        (8, (OWNER_TYPE, 0)),
    ]
    .into_iter()
    .collect::<crate::design::decode::meta::StreamTypes<'_>>();
    if source_world {
        types.insert(22, ("2E3AC990-483D-4A55-8662-C064B976A957", 0));
    }
    scope.occurrence_transfer_intent =
        occurrence_transfer::occurrence_transfer_intent(&bytes, &records, &scope, &types);
    scope
}
