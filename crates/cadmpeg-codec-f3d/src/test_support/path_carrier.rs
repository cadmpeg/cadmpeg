// SPDX-License-Identifier: Apache-2.0
//! Component path carrier records.

use super::local_reference;

pub(crate) fn carrier_record(
    class_tag: &[u8; 3],
    entity_id: u64,
    elements: &[Vec<u8>],
    transform: Option<[[f64; 4]; 4]>,
    closing: &[u8],
) -> Vec<u8> {
    let closings = [local_reference(3), local_reference(6)];
    carrier_record_closed_by(
        class_tag, entity_id, elements, transform, closing, &closings,
    )
}

/// A carrier record that ends with the two references `closings`.
pub(crate) fn carrier_record_closed_by(
    class_tag: &[u8; 3],
    entity_id: u64,
    elements: &[Vec<u8>],
    transform: Option<[[f64; 4]; 4]>,
    closing: &[u8],
    closings: &[Vec<u8>; 2],
) -> Vec<u8> {
    let mut bytes = Vec::new();
    bytes.extend_from_slice(&3_u32.to_le_bytes());
    bytes.extend_from_slice(class_tag);
    bytes.extend_from_slice(&entity_id.to_le_bytes());
    bytes.extend_from_slice(&0_u32.to_le_bytes());
    bytes.push(1);
    bytes.extend_from_slice(&u32::try_from(elements.len()).unwrap().to_le_bytes());
    bytes.extend(elements.concat());
    bytes.push(0);
    match transform {
        Some(transform) => {
            bytes.push(0);
            for value in transform.into_iter().flatten() {
                bytes.extend_from_slice(&value.to_le_bytes());
            }
        }
        None => bytes.push(1),
    }
    bytes.extend_from_slice(closing);
    bytes.extend(closings.concat());
    bytes
}

pub(crate) fn element(mut reference: Vec<u8>, discriminator: u32) -> Vec<u8> {
    reference.extend_from_slice(&discriminator.to_le_bytes());
    reference
}

pub(crate) fn single_closing_reference(record: u64, type_row: bool) -> Vec<u8> {
    let mut bytes = 1_u32.to_le_bytes().to_vec();
    bytes.extend(local_reference(record));
    if type_row {
        bytes.push(2);
        bytes.extend_from_slice(&1_u32.to_le_bytes());
        bytes.extend_from_slice(&42_u32.to_le_bytes());
        bytes.extend(local_reference(8));
    }
    bytes
}
