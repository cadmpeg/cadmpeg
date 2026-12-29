// SPDX-License-Identifier: Apache-2.0

pub(super) fn group(reference: u8) -> Vec<u8> {
    let mut payload = vec![0x81, reference, 5, 1];
    for value in [-1.0_f32, 1.0, -1.0, 1.0, -1.0, 1.0] {
        payload.extend(value.to_le_bytes());
    }
    payload.push(3);
    let mut bytes = vec![
        0xb2,
        0x13,
        0x5b,
        u8::try_from(payload.len()).expect("short root"),
        5,
    ];
    bytes.extend(payload);
    bytes
}

#[test]
fn a_family_body_group_is_admitted_by_selection_functions() {
    use super::super::{
        selected_groups_by_identity_tokens, selected_indices, Allocations, Journal,
    };
    use crate::container::body_selection::BodySelection;
    use crate::wire::records::LogicalExtents;

    let token = 42_u32;
    let end = usize::try_from(token).expect("token fits in usize");
    // `0xa8` is A-family with raw width 4 (`0xa4 + 4`); flag `0x13` has no suffix.
    let mut bytes = vec![0xa8, 0x13, 0x5b, 0, 0, 0, 0];
    bytes.extend_from_slice(&token.to_le_bytes());
    let alloc = Allocations::read_journal(&bytes, 0, Some(bytes.len()), Journal::Identity);
    assert_eq!(alloc.records.len(), 1);
    assert!(alloc.records[0].is_body_group());
    assert_eq!(selected_indices(&alloc, &[end]), Some(vec![0]));
    let extents =
        LogicalExtents::from_ranges(std::iter::once(0..bytes.len()).collect()).expect("extents");
    let selection = BodySelection {
        source: 0,
        allocation_ends: vec![end],
    };
    let selected = selected_groups_by_identity_tokens(&bytes, &extents, &selection, &[0])
        .expect("A-family class-5b flag-13 body group must be selected");
    assert_eq!(selected.groups.into_iter().collect::<Vec<_>>(), vec![0]);
}
