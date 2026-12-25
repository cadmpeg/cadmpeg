// SPDX-License-Identifier: Apache-2.0

use crate::test_support::write_marked_reference;
use cadmpeg_test_support::bytes::put_u32;
/// A synthetic frame plus the offsets the reader is expected to derive.
struct EdgeFlangeFrame {
    bytes: Vec<u8>,
    paired_at: usize,
}
/// Write the result rows at their 15-byte stride.
fn write_result_rows(
    bytes: &mut [u8],
    first_reference: usize,
    first_trailer: usize,
    rows: &[(u32, u32)],
) {
    for (ordinal, &(record_index, trailer)) in rows.iter().enumerate() {
        write_marked_reference(bytes, first_reference + ordinal * 15, record_index);
        put_u32(bytes, first_trailer + ordinal * 15, trailer);
    }
}
fn legacy_class325_two_sided_per_edge_flange_frame() -> EdgeFlangeFrame {
    use crate::layout::edge_flange_class325_334_two_sided_per_edge_fixed_operation as layout;

    let paired_at = 669;
    let mut bytes = vec![0; paired_at];
    put_u32(&mut bytes, layout::BEND_POSITION, 3);
    put_u32(&mut bytes, layout::EDGE_COUNT, 2);
    write_marked_reference(&mut bytes, layout::EDGE_WRAPPER_ONE_REFERENCE, 201);
    write_marked_reference(&mut bytes, layout::EDGE_WRAPPER_TWO_REFERENCE, 213);
    write_marked_reference(&mut bytes, layout::SETTINGS_REFERENCE, 240);
    put_u32(&mut bytes, layout::HEIGHT_DATUM, 2);
    write_marked_reference(&mut bytes, layout::ANGLE_OWNER_REFERENCE, 228);
    write_marked_reference(&mut bytes, layout::HEIGHT_OWNER_REFERENCE, 225);
    put_u32(&mut bytes, layout::REFERENCE_SIDE, 4);
    bytes[layout::THICKNESS_COPY..layout::THICKNESS_COPY + 8]
        .copy_from_slice(&0.254f64.to_le_bytes());
    put_u32(&mut bytes, layout::RESULT_COUNT, 5);
    write_result_rows(
        &mut bytes,
        layout::RESULT_ONE_REFERENCE,
        layout::RESULT_ONE_TRAILER,
        &[(501, 1), (502, 1), (503, 1), (504, 1), (505, 0)],
    );
    put_u32(&mut bytes, layout::RESULT_SEPARATOR, 1);
    write_marked_reference(&mut bytes, layout::AGGREGATE_GROUP_REFERENCE, 231);
    write_marked_reference(&mut bytes, layout::EDGE_GROUP_ONE_REFERENCE, 204);
    write_marked_reference(&mut bytes, layout::EDGE_GROUP_TWO_REFERENCE, 216);

    EdgeFlangeFrame { bytes, paired_at }
}
#[test]
fn legacy_edge_flange_result_table_rejects_each_duplicate_without_heap_growth() {
    use crate::layout::edge_flange_class325_334_two_sided_per_edge_fixed_operation as layout;
    let references = [
        201, 204, 207, 210, 213, 216, 219, 222, 225, 228, 231, 234, 237, 240, 243, 246,
    ];
    let frame = legacy_class325_two_sided_per_edge_flange_frame();
    let decode = |bytes: &[u8]| {
        crate::design::decode::scopes::sheet_metal::exact_edge_flange_operation(
            bytes,
            0,
            frame.paired_at,
            "325",
            "258",
            &references,
        )
    };
    assert!(decode(&frame.bytes).is_some());
    for ordinal in 1..5 {
        let mut bytes = frame.bytes.clone();
        write_marked_reference(&mut bytes, layout::RESULT_ONE_REFERENCE + ordinal * 15, 501);
        assert!(decode(&bytes).is_none(), "duplicate at result {ordinal}");
    }
}
