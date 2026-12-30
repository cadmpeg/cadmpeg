// SPDX-License-Identifier: Apache-2.0

use super::compact_identity;
use crate::design::decode::operands::entity_selections::parse_work_point_sketch_point_frame;

fn sketch_point_selection(identity: &[u8]) -> Vec<u8> {
    crate::design::test_support::nested_selection_envelope(
        *b"290",
        100,
        "2b40eee7-408c-429b-9216-8b6f7e9a62c9",
        [*b"260", *b"278", *b"364", *b"368"],
        identity,
        *b"348",
        104,
    )
}

#[test]
fn direct_sketch_point_selection_reads_the_compact_identity() {
    use cadmpeg_f3d_native::records::feature::work_geometry::DesignWorkPointSketchPointIdentityForm;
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
