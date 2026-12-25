// SPDX-License-Identifier: Apache-2.0

use super::compact_identity;
use crate::design::decode::operands::entity_selections::parse_work_point_sketch_point_frame;
use crate::design::test_support::selection_envelope_head;
use crate::test_support::indexed_header;

/// A direct sketch-point selection of input 100 whose identity record carries
/// `identity` after its indexed header.
fn sketch_point_selection(identity: &[u8]) -> Vec<u8> {
    let record_index = 100;
    let mut bytes = selection_envelope_head(
        *b"290",
        record_index,
        record_index + 3,
        None,
        1,
        "2b40eee7-408c-429b-9216-8b6f7e9a62c9",
    );
    indexed_header(&mut bytes, *b"260", record_index);
    indexed_header(&mut bytes, *b"278", record_index + 1);
    indexed_header(&mut bytes, *b"364", record_index + 2);
    indexed_header(&mut bytes, *b"368", record_index + 3);
    bytes.extend_from_slice(identity);
    indexed_header(&mut bytes, *b"348", record_index + 4);
    bytes
}

#[test]
fn direct_sketch_point_selection_reads_the_compact_identity() {
    use crate::records::feature::work_geometry::DesignWorkPointSketchPointIdentityForm;
    let selection = parse_work_point_sketch_point_frame(
        &sketch_point_selection(&compact_identity(304, 110)),
        100,
        0,
    )
    .expect("compact sketch-point selection");
    assert_eq!(
        selection.identity_form,
        DesignWorkPointSketchPointIdentityForm::Compact
    );
    assert_eq!(selection.sketch_record_index, 304);
    assert_eq!(selection.point_persistent_id, 110);
    assert_eq!(selection.identity_record_offset, 229);
    assert_eq!(selection.sketch_record_index_offset, 250);
    assert_eq!(selection.point_persistent_id_offset, 258);
    assert_eq!(selection.next_byte_offset, 266);
}
