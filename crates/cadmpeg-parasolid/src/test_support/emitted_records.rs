// SPDX-License-Identifier: Apache-2.0
//! Attribute and entity records that the host codecs and this crate read alike.

use crate::xt::emitted::entity::{attribute_slot_count, scan_entities};

/// The face identity family named by the test data.
const FACE_ID: &str = "FACE_ID_2001";

/// The descriptor of the non-pointer field `name`: `n_elements` values of type
/// `data_type`.
///
/// # Panics
///
/// Panics if `name` is longer than 255 bytes.
#[must_use]
pub fn field_descriptor(name: &str, n_elements: u16, data_type: u8) -> Vec<u8> {
    let mut bytes = vec![u8::try_from(name.len()).expect("name length")];
    bytes.extend(name.as_bytes());
    bytes.extend(0u16.to_be_bytes());
    bytes.extend((n_elements + 1).to_be_bytes());
    bytes.extend([1, data_type]);
    if n_elements == 1 {
        bytes.push(1);
    }
    bytes
}

/// Appends the class record and the field record of the attribute `family`.
pub fn append_definition(out: &mut Vec<u8>, family: &str, name_node: u16, definition: u16) {
    out.extend([0x00, 0x4f]);
    out.extend(
        u32::try_from(family.len())
            .expect("family length fits u32")
            .to_be_bytes(),
    );
    out.extend(name_node.to_be_bytes());
    out.extend(family.as_bytes());
    out.extend([0x00, 0x50]);
    let fields: &[u8] = if family == FACE_ID {
        &[9, 9, 1, 1]
    } else {
        &[9, 1]
    };
    out.extend(
        u32::try_from(fields.len())
            .expect("field count")
            .to_be_bytes(),
    );
    out.extend(definition.to_be_bytes());
    out.extend(1_u16.to_be_bytes());
    out.extend(name_node.to_be_bytes());
    out.extend(9000_u32.to_be_bytes());
    out.extend([0; 8]);
    out.extend(1_u16.to_be_bytes());
    out.extend([0; 14]);
    out.extend(fields);
}

/// A bare entity record whose `flo` states its slot count.
pub fn bare_entity_slots(attr: u16, seq: u32, disc: u16, flo: u8, refs: &[u16]) -> Vec<u8> {
    let mut bytes = vec![0, 0x51];
    bytes.extend_from_slice(&u32::from(flo).to_be_bytes());
    pointer(&mut bytes, attr);
    bytes.extend_from_slice(&seq.to_be_bytes());
    pointer(&mut bytes, disc);
    for reference in refs {
        pointer(&mut bytes, *reference);
    }
    bytes
}

fn pointer(out: &mut Vec<u8>, value: u16) {
    crate::pointer::write(out, u32::from(value)).unwrap();
}

/// Bare records of 7, 9, 7, and 10 slots are each read to their own end, and
/// the slot count follows `flo` alone.
#[track_caller]
pub fn assert_bare_attribute_slot_counts_use_flo_only() {
    let seven = bare_entity_slots(700, 1, 0x9999, 2, &[2, 3, 4, 5, 6, 7, 8]);
    let nine = bare_entity_slots(701, 2, 0x1a, 4, &[9, 10, 11, 12, 13, 14, 15, 16, 17]);
    let terminal = bare_entity_slots(702, 3, 0x06, 2, &[18, 19, 1, 1, 1, 1, 1]);
    let ten = bare_entity_slots(703, 4, 0x1c, 5, &[20, 21, 22, 1, 1, 23, 1, 1, 1, 1]);
    let mut bytes = seven.clone();
    bytes.extend_from_slice(&nine);
    bytes.extend_from_slice(&terminal);
    bytes.extend_from_slice(&ten);
    bytes.extend([0; 16]);

    let records = scan_entities(&bytes, false);
    assert_eq!(records.len(), 4);
    assert_eq!(records[0].refs.len(), 7);
    assert_eq!(records[0].end, seven.len());
    assert_eq!(records[1].refs.len(), 9);
    assert_eq!(records[1].end, seven.len() + nine.len());
    assert_eq!(records[2].refs, [18, 19, 1, 1, 1, 1, 1]);
    assert_eq!(records[2].end, seven.len() + nine.len() + terminal.len());
    assert_eq!(records[3].refs, [20, 21, 22, 1, 1, 23, 1, 1, 1, 1]);
    assert_eq!(
        records[3].end,
        seven.len() + nine.len() + terminal.len() + ten.len()
    );
    assert_eq!(attribute_slot_count(1), Some(6));
    assert_eq!(attribute_slot_count(3), Some(8));
    assert_eq!(attribute_slot_count(5), Some(10));
    assert_eq!(attribute_slot_count(0), None);
}

/// Serialize one payload list at `list_node` and its instance on `face_attr`
/// at the node after it.
///
/// # Panics
///
/// Panics if `payload` states more values than a `u32` counts.
pub fn append_list_instance(out: &mut Vec<u8>, payload: &[u32], face_attr: u16, list_node: u16) {
    out.extend([0x00, 0x52]);
    out.extend(
        u32::try_from(payload.len())
            .expect("payload length fits u32")
            .to_be_bytes(),
    );
    out.extend(list_node.to_be_bytes());
    for value in payload {
        out.extend(value.to_be_bytes());
    }
    out.extend([0x00, 0x51]);
    out.extend(4_u32.to_be_bytes());
    out.extend((list_node + 1).to_be_bytes());
    out.extend(0_u16.to_be_bytes());
    out.extend((list_node + 2).to_be_bytes());
    out.extend(16_u16.to_be_bytes());
    out.extend(face_attr.to_be_bytes());
    for value in [1_u16, 1, 1, 1, 1, 1, list_node, 1] {
        out.extend(value.to_be_bytes());
    }
}
