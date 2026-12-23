// SPDX-License-Identifier: Apache-2.0
//! Repeated-target occurrence placements: a one-element target path, the
//! envelope discriminator, two metadata GUIDs, the repeated target, the
//! identity flag or matrix, the final role and the closing owner reference.

use super::{cross_document_reference, local_reference};

/// A repeated-target occurrence placement whose path and final role are both
/// `role`.
pub(crate) fn repeated_target_occurrence_record(
    role: &str,
    entity_id: u64,
    envelope_discriminator: u32,
    transform: Option<[[f64; 4]; 4]>,
) -> Vec<u8> {
    repeated_target_occurrence_record_with_path_role(
        role,
        role,
        entity_id,
        envelope_discriminator,
        transform,
    )
}

/// A repeated-target occurrence placement whose path names `path_role` and
/// whose final role is `role`.
pub(crate) fn repeated_target_occurrence_record_with_path_role(
    path_role: &str,
    role: &str,
    entity_id: u64,
    envelope_discriminator: u32,
    transform: Option<[[f64; 4]; 4]>,
) -> Vec<u8> {
    let metadata_guid_a = "66666666-7777-8888-9999-aaaaaaaaaaaa";
    let metadata_guid_b = "bbbbbbbb-cccc-dddd-eeee-ffffffffffff";
    let mut bytes = Vec::new();
    bytes.extend_from_slice(&3_u32.to_le_bytes());
    bytes.extend_from_slice(b"380");
    bytes.extend_from_slice(&entity_id.to_le_bytes());
    bytes.extend_from_slice(&0_u32.to_le_bytes());
    bytes.push(1);
    bytes.extend_from_slice(&1_u32.to_le_bytes());
    bytes.extend(cross_document_reference(100, path_role));
    bytes.extend_from_slice(&1_u32.to_le_bytes());
    bytes.push(0);
    bytes.extend_from_slice(&envelope_discriminator.to_le_bytes());
    bytes.extend(
        crate::bytes::lp_utf16_bytes(metadata_guid_a)
            .expect("fixture UTF-16 code-unit count fits u32"),
    );
    bytes.extend(
        crate::bytes::lp_utf16_bytes(metadata_guid_b)
            .expect("fixture UTF-16 code-unit count fits u32"),
    );
    bytes.push(0);
    bytes.extend(cross_document_reference(100, path_role));
    match transform {
        Some(transform) => {
            bytes.push(0);
            for value in transform.into_iter().flatten() {
                bytes.extend_from_slice(&value.to_le_bytes());
            }
        }
        None => bytes.push(1),
    }
    bytes.extend_from_slice(&0_u32.to_le_bytes());
    bytes.extend(
        crate::bytes::lp_utf16_bytes(role).expect("fixture UTF-16 code-unit count fits u32"),
    );
    bytes.push(0);
    bytes.extend(local_reference(3));
    bytes
}
