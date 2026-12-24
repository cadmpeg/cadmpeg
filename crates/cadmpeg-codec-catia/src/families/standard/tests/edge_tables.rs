use crate::families::standard::fbb::parse_fbb_edge_tables;
use crate::families::standard::fbb::parse_fbb_edge_tables_width;
use crate::families::standard::fbb::parse_standard_edge_tables;
use crate::families::standard::fbb::EDGE_DELIMITER;
use crate::families::standard::tests::trim_record_at;
use std::collections::HashSet;

#[test]
fn counted_edge_arities_are_bounded_by_remaining_bytes() {
    let oversized_row = [0x01, 0x01, 0x01, 0x02, 0xff, 0xff, 0xff, 0xff, 0xff];
    assert!(parse_standard_edge_tables(&oversized_row, 0).is_none());
    assert!(parse_fbb_edge_tables_width(&oversized_row, 0, 3).is_none());
}

#[test]
fn fbb_edge_width_requires_a_complete_counted_vertex_table() {
    let mut bytes = Vec::new();
    for kind in [1, 2] {
        bytes.extend_from_slice(&[0x01, kind, 0x01, 0x02, 0x02]);
        bytes.extend_from_slice(&[0x01, 0x02, 0x03, 0x04, 0x05, 0x06]);
        bytes.extend_from_slice(&EDGE_DELIMITER);
    }
    bytes.extend_from_slice(&[0x01, 0x06, 0x01]);

    assert!(parse_fbb_edge_tables_width(&bytes, 0, 3).is_some());
    assert!(parse_fbb_edge_tables(&bytes, 0).is_none());
}

#[test]
fn standard_edge_tables_use_the_fixed_u16_width_when_rows_are_empty() {
    let mut bytes = vec![
        0x30, 0x04, 0x04, 0xff, 0xd2, 0xd2, 0xd2, 0xd2, 0x30, 0x04, 0x04, 0xff, 0xd2, 0xd2, 0xd2,
        0xd2,
    ];
    for kind in [1, 2] {
        bytes.extend_from_slice(&[0x01, kind, 0x00]);
        bytes.extend_from_slice(&EDGE_DELIMITER);
    }
    bytes.extend_from_slice(&[0x01, 0x06, 0x03]);
    for xyz in [[0.0f32, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]] {
        bytes.extend_from_slice(&[0x05, 0x08, 0x01]);
        for value in xyz {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
    }

    let points = crate::test_support::with_service_context(|ctx| {
        crate::families::standard::fbb::standard_vertex_points(ctx, &bytes)
    })
    .expect("compute the standard vertex points")
    .expect("standard vertex table");
    assert_eq!(points.len(), 3);
}

#[test]
fn trim_primitive_counts_are_bounded_by_remaining_bytes() {
    let oversized_primitives = [
        0x01, 0x46, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x01, 0x00, 0x00,
        0x00,
    ];
    assert!(trim_record_at(&oversized_primitives, 2).is_none());
}

#[test]
fn native_edge_carrier_binding_requires_equal_object_identity() {
    use crate::families::standard::decode::standard_native_support_edge_ids;
    use crate::families::standard::records::{StandardCurveGeometry, StandardCurveSupport};

    let supports = [
        StandardCurveSupport {
            pos: 0,
            tag: 70,
            faces: [0, 0],
            geometry: StandardCurveGeometry::Line,
        },
        StandardCurveSupport {
            pos: 1,
            tag: 900,
            faces: [0, 0],
            geometry: StandardCurveGeometry::Line,
        },
    ];
    let native_support_ids = HashSet::from([70, 71]);
    assert_eq!(
        standard_native_support_edge_ids(&supports, &native_support_ids),
        vec![Some(70), None]
    );

    assert_eq!(
        standard_native_support_edge_ids(&supports[1..], &HashSet::from([900])),
        vec![Some(900)]
    );
}
