// SPDX-License-Identifier: Apache-2.0
//! Source streams for membership and point-value binding controls.

use super::test_object_graph::{
    catalog_stream, entity_table_record_with_value, object_graph_record, paired_object_graph,
    GraphRecord, SeparatorField,
};

pub(crate) fn finite_pair(first: u64, second: u64) -> Vec<u8> {
    let mut value = vec![0x91, 0x86, 0xe8, 0xe4, 0x07, 0x37, 0x83, 0x81, 0xe6];
    value.extend_from_slice(&first.to_le_bytes());
    value.push(0xe6);
    value.extend_from_slice(&second.to_le_bytes());
    value.extend_from_slice(&[0xfe, 0xfe]);
    value
}

pub(crate) fn roster() -> Vec<u8> {
    vec![
        0x3b, 0x85, 0x81, 0x83, 0x81, 0x83, 0x81, 0x84, 0x81, 0xce, 0x81, 0x81, 0x85, 0xfe,
    ]
}

pub(crate) fn sketch_bindings_source(
    roster: &[u8],
    coordinate_value: &[u8],
    compact_sketch: bool,
    compact_points: bool,
    point_class: &str,
) -> Vec<u8> {
    let compact =
        |head: &[u8], payload: &[u8]| -> GraphRecord { object_graph_record(head, payload).into() };
    let plain = |lead: u8, owner: u32, storage: Option<u32>| {
        SeparatorField::new(lead, 0xa6, owner, 6, storage).with_payload(&[0xfe])
    };
    let point = || {
        if compact_points {
            compact(&[0x12, 0x83, 0x85], &[0xfe])
        } else {
            SeparatorField::new(0x14, 0xa5, 3, 5, None).with_payload(&[0xfe])
        }
    };
    let sketch = if compact_sketch {
        compact(&[0x12, 0x88, 0x84], roster)
    } else {
        SeparatorField::new(0x54, 0xa4, 8, 4, Some(3)).with_payload(roster)
    };
    let records = [
        sketch,
        plain(0x54, 5, Some(3)),
        plain(0x54, 5, Some(3)),
        point(),
        plain(0x14, 1, None),
        plain(0x14, 2, None),
        point(),
        plain(0x14, 9, None),
    ];
    let (entities, objects): (Vec<_>, Vec<_>) = (1..)
        .zip(&records)
        .map(|(identity, record)| {
            let value = if identity == 3 {
                coordinate_value
            } else {
                &[0xfe]
            };
            (
                record.entity_record(identity, value),
                record.object_record(),
            )
        })
        .unzip();
    let mut source = paired_object_graph(entities, &objects);
    source.extend(catalog_stream(&[
        "CATCatalogManager",
        "catalogManager",
        "catalogLinks",
        "",
        "PRTSketch",
        point_class,
        "Value",
    ]));
    source
}

pub(crate) fn positive_sketch_bindings_source() -> Vec<u8> {
    sketch_bindings_source(
        &roster(),
        &finite_pair(1.25_f64.to_bits(), (-0.0_f64).to_bits()),
        false,
        false,
        "2DPoint",
    )
}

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
        0x82, 0x86, 0xe8, 0xe0, 0x07, 0x37, 0x8a, 0x81, 0xe8, 0xe7, 0xe8, 0xe8, 0xe8, 0xe7, 0xe8,
        0xe8, 0xe8, 0xfe,
    ];
    let pair = placed_sketch_pair();
    let sketch = SeparatorField::new(0x04, 0xa4, 2, 4, None);
    let entities = [
        sketch.entity_record(1, &[0xfe]),
        entity_table_record_with_value(2, &[0xfe]),
        entity_table_record_with_value(3, &pair),
        entity_table_record_with_value(4, &[0xfe]),
        entity_table_record_with_value(5, &frame),
        entity_table_record_with_value(6, &[0xfe]),
    ];
    let objects = [
        sketch.object_record(&[0x3b, 0x83, 0x81, 0x86, 0x81, 0x84, 0x81, 0xfe]),
        object_graph_record(&[0x12, 0x82, 0x85], &[0xfe]),
        object_graph_record(&[0x12, 0x82, 0x85], &[0xfe]),
        object_graph_record(&[0x12, 0x83, 0x86], &[0xfe]),
        object_graph_record(&[0x12, 0x82, 0x85], &[0xfe]),
        object_graph_record(&[0x12, 0x81, 0x85], &[0xfe]),
    ];
    let mut stream = paired_object_graph(entities, &objects);
    stream.extend(catalog_stream(&[
        "CATCatalogManager",
        "catalogManager",
        "catalogLinks",
        "",
        "PRTSketch",
        "Length",
        "2DPoint",
    ]));
    super::test_container::outer_container_catpart(&stream).0
}
