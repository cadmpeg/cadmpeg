// SPDX-License-Identifier: Apache-2.0
//! Counted incidence grammar and fixed-nine dialect separation.

/// The records of `bytes` read once for each of two sources over all of it.
fn two_source_records(bytes: &[u8]) -> Vec<crate::wire::records::ConsolidatedRecord> {
    crate::wire::records::consolidated_records_in_range_sources(
        bytes,
        [
            std::iter::once(0..bytes.len()),
            std::iter::once(0..bytes.len()),
        ],
    )
}

#[test]
fn fixed_nine_packets_are_not_counted_allocation_programs() {
    for bytes in [
        crate::test_support::test_b2::b2_owner_packet_stream(),
        crate::test_support::test_b2::b2_width_coded_owner_packet_stream(),
        crate::test_support::test_b2::b2_all_compact_owner_packet_stream(),
    ] {
        let records = crate::wire::records::consolidated_records(&bytes);
        assert_eq!(
            crate::families::b2::records::b2_owner_packets_from_records(&bytes, &records).count(),
            1
        );
        let counted = crate::test_support::with_service_context(|_ctx| {
            crate::families::b2::records::b2_counted_owners_from_records(&bytes, &records)
        });
        assert!(counted.is_empty());
    }
}

#[test]
fn counted_incidence_keeps_distinct_sources_at_the_same_physical_offsets() {
    let bytes = crate::test_support::test_b2::b2_adjacent_face_counted_owner_stream();
    let records = two_source_records(&bytes);
    let relations = crate::test_support::with_service_context(|_ctx| {
        crate::families::b2::records::b2_adjacent_face_counted_owners_from_records(&bytes, &records)
    });
    assert_eq!(relations.len(), 2);
    assert_eq!(relations[0].owner.source_index, 0);
    assert_eq!(relations[1].owner.source_index, 1);
}

#[test]
fn counted_incidence_rejects_mismatched_reference_forms_and_bridge_class() {
    for (offset, replacement) in [(6, 0x05), (41, 0x03), (18, 0x30), (25, 0x30)] {
        let mut bytes = six_edge_incidence_stream();
        bytes[offset] = replacement;
        let records = crate::wire::records::consolidated_records(&bytes);
        let relations = crate::test_support::with_service_context(|_ctx| {
            crate::families::b2::records::b2_adjacent_face_counted_owners_from_records(
                &bytes, &records,
            )
        });
        assert!(relations.is_empty(), "offset {offset}");
    }
}

fn six_edge_incidence_stream() -> Vec<u8> {
    let mut bytes = Vec::new();
    bytes.extend_from_slice(&[0xb2, 0x03, 0x5f, 0x04, 0x05, 0x82, 0x07, 0x0b, 0x03]);
    bytes.extend_from_slice(&[0xb2, 0x03, 0x30, 0x02, 0x05, 0x80, 0x01]);
    bytes.extend_from_slice(&[0xb2, 0x03, 0x37, 0x02, 0x05, 0x81, 0x05]);
    bytes.extend_from_slice(&[
        0xb2, 0x03, 0x62, 0x14, 0x05, 0x8d, 0x03, 0x03, 0x03, 0x03, 0x03, 0x03, 0x03, 0x03, 0x03,
        0x03, 0x03, 0x03, 0x05, 0x86, 0x41, 0x17, 0xdc, 0x03, 0x01,
    ]);
    bytes
}
