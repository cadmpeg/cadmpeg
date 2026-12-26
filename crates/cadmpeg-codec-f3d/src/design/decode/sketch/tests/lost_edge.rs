// SPDX-License-Identifier: Apache-2.0

use crate::design::decode::sketch::decode_lost_edge_references_from_stream;
use crate::test_support::indexed_header;

fn lost_edge_bytes() -> Vec<u8> {
    let marker = b"EDGE_REFERENCE_LOST";
    let mut bytes = Vec::new();
    indexed_header(&mut bytes, *b"281", 41);
    bytes.extend_from_slice(&[0; 14]);
    bytes.extend_from_slice(
        &(u32::try_from(marker.len()).expect("fixture value fits u32")).to_le_bytes(),
    );
    bytes.extend_from_slice(marker);
    indexed_header(&mut bytes, *b"282", 42);
    bytes
}

#[test]
fn lost_edge_reference_scan_preserves_record_fields() {
    let bytes = lost_edge_bytes();
    let mut references = Vec::new();
    decode_lost_edge_references_from_stream("BulkStream.dat", &bytes, &mut references)
        .expect("valid lost edge record");
    assert_eq!(references.len(), 1);
    assert_eq!(
        references[0].id,
        cadmpeg_f3d_native::ids::native_lost_edge_reference_id("BulkStream.dat", 0)
    );
    assert_eq!(references[0].record_index, 41);
    assert_eq!(references[0].next_record_index, 42);
}
