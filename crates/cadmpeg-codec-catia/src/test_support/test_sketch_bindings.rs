// SPDX-License-Identifier: Apache-2.0
//! A part with one placed sketch.

use super::test_object_graph::{
    catalog_stream, class_definition, entity_table_record_with_definition_and_value,
    object_graph_from_records, object_graph_record,
};

/// The point pair of [`placed_sketch_catpart`].
pub(crate) fn placed_sketch_pair() -> Vec<u8> {
    let mut pair = vec![0x91, 0x85, 0xe8, 0xe4, 0x07, 0x37, 0x83, 0x81, 0xe6];
    pair.extend_from_slice(&5.75_f64.to_le_bytes());
    pair.push(0xe6);
    pair.extend_from_slice(&12.64_f64.to_le_bytes());
    pair.extend_from_slice(&[0xfe, 0xfe]);
    pair
}

/// A part whose one sketch record holds a placement frame and a point pair.
pub(crate) fn placed_sketch_catpart() -> Vec<u8> {
    let frame = [
        0x3d, 0x86, 0xe8, 0xe0, 0x07, 0x37, 0x8a, 0x81, 0xe8, 0xe7, 0xe8, 0xe8, 0xe8, 0xe7, 0xe8,
        0xe8, 0xe8, 0xfe,
    ];
    let pair = placed_sketch_pair();
    let records = [
        object_graph_record(
            &[0x14, 0x01, 0x88, 0x83],
            &[0x3e, 0x83, 0x81, 0x86, 0x81, 0x84, 0x81, 0x3c, 0x86, 0xfe],
        ),
        object_graph_record(&[0x12, 0x86, 0x83], &[0xfe]),
        object_graph_record(&[0x12, 0x86, 0x83], &[0xfe]),
        object_graph_record(&[0x12, 0x87, 0x84], &[0xfe]),
        object_graph_record(&[0x12, 0x86, 0x83], &[0xfe]),
        object_graph_record(&[0x12, 0x86, 0x82], &[0xfe]),
    ];
    let mut stream = Vec::new();
    for ((id, value), record) in [
        (1, &[0xfe][..]),
        (2, &[0xfe][..]),
        (3, pair.as_slice()),
        (4, &[0xfe][..]),
        (5, frame.as_slice()),
        (6, &[0xfe][..]),
    ]
    .into_iter()
    .zip(&records)
    {
        let definition = if id == 1 {
            vec![0x00, 0x08, 0x3b, 0x38]
        } else {
            class_definition(record)
        };
        stream.extend(entity_table_record_with_definition_and_value(
            id,
            &definition,
            value,
        ));
    }
    stream.push(0xde);
    stream.extend(object_graph_from_records(&records));
    stream.extend(catalog_stream(&[
        "CATCatalogManager",
        "catalogManager",
        "catalogLinks",
        "",
        "Sketch",
        "Length",
        "2DPoint",
        "PRTSketch",
        "AbsoluteAxis",
        "DataBloc",
        "_FtrList",
    ]));
    super::test_container::outer_container_catpart(&stream).0
}
