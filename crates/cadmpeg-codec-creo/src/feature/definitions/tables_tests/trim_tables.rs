// SPDX-License-Identifier: Apache-2.0

use super::trim_vertex_corner;
use crate::feature::definitions::order_table;
use crate::feature::definitions::positional_order_table;
use crate::feature::definitions::test_support::with_points;
use crate::feature::definitions::{
    FeatureSectionPoint, FeatureSegment, FeatureSegmentKind, FeatureSegmentTable,
    FeatureVariableRow, FeatureVariableTable, ScalarLane, VariableType,
};
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::scalar::FinitePoint2;

#[test]
fn trim_vertex_intersection_resolves_settled_carrier_pairs() {
    let segment = |kind, center_id, radius_ref, external_id| FeatureSegment {
        construction: false,
        kind,
        directions: [None; 3],
        center_id,
        arc_orientation: center_id.map(|_| 0),
        vertical_horizontal: None,
        radius_ref,
        radius2_ref: None,
        external_id,
        body: Vec::new(),
        offset: 0,
    };
    let segment_table = |rows: Vec<FeatureSegment>| FeatureSegmentTable {
        declared_count: u32::try_from(rows.len()).expect("fixture value fits u32"),
        entity_ref: None,
        rows: (rows)
            .into_iter()
            .map(crate::feature::segment_rows::SegmentRow::Ordinary)
            .collect(),
        offset: 0,
    };
    let point = |point_id, u, v| FeatureSectionPoint {
        point_id,
        u: Some(u),
        v: Some(v),
    };
    let radius = |key, value| FeatureVariableRow {
        variable_type: crate::feature::definitions::VariableType::Radius,
        key,
        value: ScalarLane::Value(value),
        value_body: Vec::new(),
        guess: ScalarLane::Undefined,
        guess_body: Vec::new(),
        known: None,
        homogeneity: None,
        uvar_id: None,
        offset: 0,
    };
    let variables = |points: Vec<FeatureSectionPoint>, rows: Vec<FeatureVariableRow>| {
        with_points(
            FeatureVariableTable {
                rows_end: 0,
                declared_count: u32::try_from(rows.len()).expect("fixture value fits u32"),
                entity_ref: None,
                rows,
                offset: 0,
            },
            points,
        )
    };

    let bounded_unique = segment_table(vec![
        segment(FeatureSegmentKind::Line([1, 2]), None, None, 9),
        segment(FeatureSegmentKind::Arc([3, 4]), Some(5), Some(6), 10),
    ]);
    let bounded_unique_variables = variables(
        vec![
            point(1, 0.0, 0.0),
            point(2, 2.0, 0.0),
            point(3, 0.0, 1.0),
            point(4, 0.0, -1.0),
            point(5, 0.0, 0.0),
        ],
        vec![radius(6, 1.0)],
    );
    assert_eq!(
        trim_vertex_corner(
            &[9, 10],
            Some(&bounded_unique),
            Some(&bounded_unique_variables),
        ),
        FinitePoint2::new(Point2::new(1.0, 0.0))
    );
    let mut incomplete_bounded_unique = bounded_unique.clone();
    incomplete_bounded_unique.declared_count += 1;
    assert_eq!(
        trim_vertex_corner(
            &[9, 10],
            Some(&incomplete_bounded_unique),
            Some(&bounded_unique_variables),
        ),
        FinitePoint2::new(Point2::new(1.0, 0.0))
    );
    let mut derived_radius = bounded_unique_variables.clone();
    derived_radius
        .rows
        .retain(|row| row.variable_type != VariableType::Radius);
    derived_radius.declared_count =
        u32::try_from(derived_radius.rows.len()).expect("fixture value fits u32");
    assert_eq!(
        trim_vertex_corner(&[9, 10], Some(&bounded_unique), Some(&derived_radius)),
        FinitePoint2::new(Point2::new(1.0, 0.0))
    );
    let conflicting_radius = variables(bounded_unique_variables.points(), vec![radius(6, 2.0)]);
    assert!(
        trim_vertex_corner(&[9, 10], Some(&bounded_unique), Some(&conflicting_radius),).is_none()
    );

    let secant = segment_table(vec![
        segment(FeatureSegmentKind::Line([1, 2]), None, None, 9),
        segment(FeatureSegmentKind::Arc([3, 4]), Some(5), Some(6), 10),
    ]);
    let secant_variables = variables(
        vec![
            point(1, -2.0, 0.0),
            point(2, 2.0, 0.0),
            point(3, 0.0, 1.0),
            point(4, 0.0, -1.0),
            point(5, 0.0, 0.0),
        ],
        vec![radius(6, 1.0)],
    );
    assert!(trim_vertex_corner(&[9, 10], Some(&secant), Some(&secant_variables)).is_none());

    let tangent_circles = segment_table(vec![
        segment(FeatureSegmentKind::Arc([1, 2]), Some(5), Some(6), 9),
        segment(FeatureSegmentKind::Arc([3, 4]), Some(7), Some(8), 10),
    ]);
    let tangent_circle_variables = variables(
        vec![
            point(1, 1.0, 0.0),
            point(2, -1.0, 0.0),
            point(3, 3.0, 0.0),
            point(4, 1.0, 0.0),
            point(5, 0.0, 0.0),
            point(7, 2.0, 0.0),
        ],
        vec![radius(6, 1.0), radius(8, 1.0)],
    );
    assert_eq!(
        trim_vertex_corner(
            &[9, 10],
            Some(&tangent_circles),
            Some(&tangent_circle_variables),
        ),
        FinitePoint2::new(Point2::new(1.0, 0.0))
    );

    let mut rounded_circle_variables = tangent_circle_variables.clone();
    for row in &mut rounded_circle_variables.rows {
        if row.key == 7 && row.value == ScalarLane::Value(2.0) {
            row.value = ScalarLane::Value(2.0 + 1e-10);
        }
    }
    let corner = trim_vertex_corner(
        &[9, 10],
        Some(&tangent_circles),
        Some(&rounded_circle_variables),
    )
    .expect("the arcs touch within the rounding of their coordinates");
    assert!((corner.u - 1.0).abs() <= 1e-10 && corner.v == 0.0);

    let secant_circles = segment_table(vec![
        segment(FeatureSegmentKind::Arc([1, 2]), Some(5), Some(6), 9),
        segment(FeatureSegmentKind::Arc([3, 4]), Some(7), Some(8), 10),
    ]);
    let secant_circle_variables = variables(
        vec![
            point(1, 1.0, 0.0),
            point(2, -1.0, 0.0),
            point(3, 1.0, 1.0),
            point(4, 1.0, -1.0),
            point(5, 0.0, 0.0),
            point(7, 1.0, 0.0),
        ],
        vec![radius(6, 1.0), radius(8, 1.0)],
    );
    assert!(trim_vertex_corner(
        &[9, 10],
        Some(&secant_circles),
        Some(&secant_circle_variables),
    )
    .is_none());
}

#[test]
fn trim_vertex_corner_rejects_shared_point_contradicting_arc_radius() {
    let segment = |kind, center_id, radius_ref, external_id| FeatureSegment {
        construction: false,
        kind,
        directions: [None; 3],
        center_id,
        arc_orientation: center_id.map(|_| 0),
        vertical_horizontal: None,
        radius_ref,
        radius2_ref: None,
        external_id,
        body: Vec::new(),
        offset: 0,
    };
    let segments = FeatureSegmentTable {
        declared_count: 2,
        entity_ref: None,
        rows: [
            segment(FeatureSegmentKind::Line([1, 2]), None, None, 9),
            segment(FeatureSegmentKind::Arc([2, 3]), Some(5), Some(6), 10),
        ]
        .into_iter()
        .map(crate::feature::segment_rows::SegmentRow::Ordinary)
        .collect(),
        offset: 0,
    };
    let point = |point_id, u, v| FeatureSectionPoint {
        point_id,
        u: Some(u),
        v: Some(v),
    };
    let variables = with_points(
        FeatureVariableTable {
            rows_end: 0,
            declared_count: 1,
            entity_ref: None,
            rows: vec![FeatureVariableRow {
                variable_type: VariableType::Radius,
                key: 6,
                value: ScalarLane::Value(5.0),
                value_body: Vec::new(),
                guess: ScalarLane::Undefined,
                guess_body: Vec::new(),
                known: None,
                homogeneity: None,
                uvar_id: None,
                offset: 0,
            }],
            offset: 0,
        },
        vec![
            point(1, 0.0, 0.0),
            point(2, 1.0, 0.0),
            point(3, 0.0, 1.0),
            point(5, 0.0, 0.0),
        ],
    );
    assert!(trim_vertex_corner(&[9, 10], Some(&segments), Some(&variables)).is_none());
}

#[test]
fn trim_vertex_corner_keeps_shared_point_with_unresolved_arc_center() {
    let segment = |kind, center_id, radius_ref, external_id| FeatureSegment {
        construction: false,
        kind,
        directions: [None; 3],
        center_id,
        arc_orientation: center_id.map(|_| 0),
        vertical_horizontal: None,
        radius_ref,
        radius2_ref: None,
        external_id,
        body: Vec::new(),
        offset: 0,
    };
    let point = |point_id, u, v| FeatureSectionPoint {
        point_id,
        u: Some(u),
        v: Some(v),
    };
    let variables = with_points(
        FeatureVariableTable {
            rows_end: 0,
            declared_count: 0,
            entity_ref: None,
            rows: Vec::new(),
            offset: 0,
        },
        vec![point(1, 0.0, 0.0), point(2, 1.0, 0.0), point(3, 0.0, 1.0)],
    );
    for center_id in [None, Some(99)] {
        let segments = FeatureSegmentTable {
            declared_count: 2,
            entity_ref: None,
            rows: [
                segment(FeatureSegmentKind::Line([1, 2]), None, None, 9),
                segment(FeatureSegmentKind::Arc([2, 3]), center_id, Some(6), 10),
            ]
            .into_iter()
            .map(crate::feature::segment_rows::SegmentRow::Ordinary)
            .collect(),
            offset: 0,
        };
        let corner = trim_vertex_corner(&[9, 10], Some(&segments), Some(&variables))
            .expect("the shared point is stored");
        assert_eq!((corner.u, corner.v), (1.0, 0.0));
    }
}

#[test]
fn segment_table_is_incomplete_when_rows_are_skipped_by_resync() {
    let mut payload = b"segtab_ptr\0\xf8\x02\xf7\x42\xf2\xf7\x42\xe2".to_vec();
    payload.extend_from_slice(&[0xff, 0xe2]);
    payload.extend_from_slice(&[10, 0, 0, 0, 0xf6, 1, 2, 0, 0, 1, 0xf6, 20, 0xe2, 0xe3]);
    payload.extend_from_slice(&[10, 0, 0, 0, 0xf6, 1, 3, 0, 0, 1, 0xf6, 21, 0xe2]);
    let table = crate::feature::definitions::segment_table(&payload, 0, payload.len())
        .expect("segment table");
    assert!(!table.is_complete());
}

#[test]
fn segment_table_accepts_single_compound_close_separator_between_rows() {
    let mut single = b"segtab_ptr\0\xf8\x02\xf7\x42\xf2\xf7\x42\xe2".to_vec();
    single.extend_from_slice(&[10, 0, 0, 0, 0xf6, 1, 2, 0, 0, 1, 0xf6, 20, 0xe2, 0xe3]);
    single.extend_from_slice(&[10, 0, 0, 0, 0xf6, 1, 3, 0, 0, 1, 0xf6, 21, 0xe2]);
    assert!(
        crate::feature::definitions::segment_table(&single, 0, single.len())
            .expect("single separator")
            .is_complete()
    );

    let mut double = b"segtab_ptr\0\xf8\x02\xf7\x42\xf2\xf7\x42\xe2".to_vec();
    double.extend_from_slice(&[10, 0, 0, 0, 0xf6, 1, 2, 0, 0, 1, 0xf6, 20, 0xe2, 0xe3, 0xe3]);
    double.extend_from_slice(&[10, 0, 0, 0, 0xf6, 1, 3, 0, 0, 1, 0xf6, 21, 0xe2]);
    assert!(
        !crate::feature::definitions::segment_table(&double, 0, double.len())
            .expect("double separator")
            .is_complete()
    );
}

#[test]
fn relation_operand_vectors_rejects_overflowing_repeat_code() {
    let mut bytes = vec![1; 11];
    bytes.push(0xe6);
    assert!(crate::feature::definitions::relation_operand_vectors(&bytes).is_none());
}

#[test]
fn positional_tables_reject_duplicate_table_headers() {
    use crate::feature::definitions::{
        positional_dimension_table, positional_relation_table, positional_trim_entity_table,
        TrimTableClasses,
    };
    let payload = b"\xf8\x01\xf7\x42\xfb\xe2\xf7\x43\x01\x02\x00\xe2\
        \xf8\x01\xf7\x42\xfb\xe2\xf7\x43\x03\x04\x00\xe2";
    let cache = crate::scalar::ScalarCache::default();
    assert!(positional_order_table(payload, 0, payload.len(), 0x42).is_none());
    assert!(positional_dimension_table(payload, 0, payload.len(), 0x42, &cache).is_none());
    assert!(positional_relation_table(payload, 0, payload.len(), 0x42).is_none());
    assert!(positional_trim_entity_table(
        payload,
        0,
        payload.len(),
        TrimTableClasses {
            table: 0x42,
            bucket: 0x43,
            entry: 0x44,
        },
        None,
    )
    .is_none());
}

fn reference_order_tables(
    prototype_reference: Option<&[u8]>,
    rows: &[u8],
) -> [crate::feature::definitions::FeatureOrderTable; 2] {
    let mut named = b"order_table\0\xf8\x03\xf7\x42\xfb\xe2\
        \xe0\x01ext_id\0\x09\xe0\x01int_id\0\x01\xe0\x01bitmask\0\x00"
        .to_vec();
    let mut positional = b"prefix\xf8\x03\xf7\x42\xfb\xe2\xf7\x43\x09\x01\x00".to_vec();
    if let Some(reference) = prototype_reference {
        named.extend_from_slice(b"\xe0\x01rg_ref_id\0");
        named.extend_from_slice(reference);
        positional.extend_from_slice(reference);
    }
    for payload in [&mut named, &mut positional] {
        payload.extend_from_slice(b"\xf1\xf7\x42\xe2");
        payload.extend_from_slice(rows);
    }
    [
        order_table(&named, 0, named.len()).expect("named order-table header"),
        positional_order_table(&positional, 0, positional.len(), 66)
            .expect("positional order-table header"),
    ]
}

#[test]
fn an_entity_separator_ends_the_last_order_row() {
    for (rows, count) in [
        (
            b"\x0a\x02\x01\xe2\x0b\x03\x00\xf2\xf7\x50\xe2".as_slice(),
            2,
        ),
        (b"\x0a\x02\x01\xf2\xf7\x50\xe2\x0b\x03\x00\xe2", 1),
    ] {
        for table in reference_order_tables(None, rows) {
            assert_eq!(table.rows.len(), count + 1);
            assert_eq!(table.rows[1].external_id, 10);
            assert_eq!(table.is_complete(), count == 2);
        }
    }
}

#[test]
fn order_tables_require_the_null_rg_ref_id_on_each_row() {
    for suffix in [b"".as_slice(), b"\x01", b"\xe0\x01next\0", b"\xf6\xf6"] {
        let mut rows = b"\x0a\x02\x01\xf6\xe2\x0b\x03\x00".to_vec();
        rows.extend_from_slice(suffix);
        for table in reference_order_tables(Some(b"\xf6"), &rows) {
            assert!(!table.is_complete());
            assert_eq!(table.rows.len(), 2);
            assert_eq!(table.rows[0].external_id, 9);
            assert_eq!(table.rows[1].external_id, 10);
            assert_eq!(table.internal_id(10), None);
            assert_eq!(table.external_id(2), None);
        }
    }
}

#[test]
fn named_trim_vertex_resolves_a_shared_point_only_with_unique_segments() {
    let payload =
        crate::feature::definitions::test_support::named_trim_tables(27, [81, 82], [27, 28]);
    let segment = |external_id, point_ids| FeatureSegment {
        construction: false,
        kind: FeatureSegmentKind::Line(point_ids),
        directions: [None; 3],
        center_id: None,
        arc_orientation: None,
        vertical_horizontal: None,
        radius_ref: None,
        radius2_ref: None,
        external_id,
        body: Vec::new(),
        offset: 0,
    };
    let variables = with_points(
        FeatureVariableTable {
            rows_end: 0,
            declared_count: 0,
            entity_ref: None,
            rows: Vec::new(),
            offset: 0,
        },
        vec![FeatureSectionPoint {
            point_id: 53,
            u: Some(6.25),
            v: Some(-3.5),
        }],
    );
    for ambiguous in [false, true] {
        let mut rows = vec![segment(27, [52, 53]), segment(28, [53, 54])];
        if ambiguous {
            rows.push(segment(27, [55, 56]));
        }
        let segments = FeatureSegmentTable {
            declared_count: u32::try_from(rows.len()).expect("fixture count fits"),
            entity_ref: None,
            rows: rows
                .into_iter()
                .map(crate::feature::segment_rows::SegmentRow::Ordinary)
                .collect(),
            offset: 0,
        };
        let table = crate::feature::definitions::trim_vertex_table(
            &payload,
            0,
            payload.len(),
            Some(&segments),
            Some(&variables),
            None,
        )
        .expect("named vertex table");
        let expected = (!ambiguous).then_some(cadmpeg_ir::math::Point2::new(6.25, -3.5));
        assert_eq!(
            table.rows[0]
                .section_coordinates
                .map(cadmpeg_ir::scalar::FinitePoint2::get),
            expected
        );
    }
}

#[test]
fn named_trim_vertex_does_not_fall_through_on_ambiguous_or_refused_trim_entities() {
    let payload =
        crate::feature::definitions::test_support::named_trim_tables(27, [81, 82], [27, 28]);
    let segment = |external_id, point_ids| FeatureSegment {
        construction: false,
        kind: FeatureSegmentKind::Line(point_ids),
        directions: [None; 3],
        center_id: None,
        arc_orientation: None,
        vertical_horizontal: None,
        radius_ref: None,
        radius2_ref: None,
        external_id,
        body: Vec::new(),
        offset: 0,
    };
    let segments =
        crate::test_support::segment_table(vec![segment(27, [52, 53]), segment(28, [53, 54])]);
    let variables = with_points(
        FeatureVariableTable {
            rows_end: 0,
            declared_count: 0,
            entity_ref: None,
            rows: Vec::new(),
            offset: 0,
        },
        vec![FeatureSectionPoint {
            point_id: 53,
            u: Some(6.25),
            v: Some(-3.5),
        }],
    );
    let trim_row = |external_id| crate::feature::definitions::FeatureTrimEntity {
        external_id,
        mode: Some(0),
        vertices: [1, 2],
        kind: crate::feature::definitions::TrimEntityKind::Line,
        offset: 0,
    };
    let ambiguous_trim = crate::feature::definitions::FeatureTrimEntityTable {
        declared_count: Some(1),
        entity_ref: None,
        entry_ref: None,
        buckets: vec![crate::feature::definitions::FeatureTrimBucket {
            index: 0,
            declared_entry_count: 2,
            decoded_entry_count: Some(2),
            offset: 0,
        }],
        rows: vec![trim_row(27), trim_row(27)],
        solved_external_ids: Vec::new(),
        offset: 0,
    };
    let table = crate::feature::definitions::trim_vertex_table(
        &payload,
        0,
        payload.len(),
        Some(&segments),
        Some(&variables),
        Some(&ambiguous_trim),
    )
    .expect("named vertex table");
    assert_eq!(table.rows[0].section_coordinates, None);
    assert_eq!(
        crate::feature::definitions::resolve_trim_vertex_segment_id(
            Some(&ambiguous_trim),
            Some(&segments),
            27,
        ),
        None
    );

    let incomplete_trim = crate::feature::definitions::FeatureTrimEntityTable {
        declared_count: Some(1),
        entity_ref: None,
        entry_ref: None,
        buckets: vec![crate::feature::definitions::FeatureTrimBucket {
            index: 0,
            declared_entry_count: 2,
            decoded_entry_count: Some(1),
            offset: 0,
        }],
        rows: vec![trim_row(27)],
        solved_external_ids: Vec::new(),
        offset: 0,
    };
    let table = crate::feature::definitions::trim_vertex_table(
        &payload,
        0,
        payload.len(),
        Some(&segments),
        Some(&variables),
        Some(&incomplete_trim),
    )
    .expect("named vertex table");
    assert_eq!(table.rows[0].section_coordinates, None);
    assert_eq!(
        crate::feature::definitions::resolve_trim_vertex_segment_id(
            Some(&incomplete_trim),
            Some(&segments),
            27,
        ),
        None
    );

    let without_trim = crate::feature::definitions::trim_vertex_table(
        &payload,
        0,
        payload.len(),
        Some(&segments),
        Some(&variables),
        None,
    )
    .expect("named vertex table");
    assert_eq!(
        without_trim.rows[0]
            .section_coordinates
            .map(cadmpeg_ir::scalar::FinitePoint2::get),
        Some(cadmpeg_ir::math::Point2::new(6.25, -3.5))
    );
}

#[test]
fn segment_table_accepts_structural_trailers_between_rows() {
    let first = [10, 0, 0, 0, 0xf6, 1, 2, 0, 0, 1, 0xf6, 20, 0xe2];
    let second = [10, 0, 0, 0, 0xf6, 1, 3, 0, 0, 1, 0xf6, 21, 0xe2];
    let table = |separator: &[u8]| {
        let mut payload = b"segtab_ptr\0\xf8\x02\xf7\x42\xf2\xf7\x42\xe2".to_vec();
        payload.extend_from_slice(&first);
        payload.extend_from_slice(separator);
        payload.extend_from_slice(&second);
        crate::feature::definitions::segment_table(&payload, 0, payload.len())
            .expect("segment table")
    };
    for trailer in [
        b"\xe3\xe2\x00\xf6\xe2".as_slice(),
        b"\xe3\xe2\x18\x03\xe2",
        b"\x08\xe3\xe2\x00\xf6\xe2",
        b"\xf0\xf7\x42\x08\xf7\x3e\xe3\xe2\x00\xf6\xe2",
    ] {
        assert!(table(trailer).is_complete(), "{trailer:02x?}");
    }
    let mut damaged = vec![10, 0, 0, 0, 0xf6, 0xe2];
    damaged.extend_from_slice(b"\xe3\xe2\x00\xf6\xe2");
    assert!(!table(&damaged).is_complete());
}

#[test]
fn trim_entry_field_and_segment_slots_accept_c0_to_ff_nulls() {
    let payload = b"ent_tab\0\xf1\xf8\x01\xf7\x42\xfb\xe2\
        chains\0\xf8\x01\xf7\x42\xfb\xe2\
        bucket_index\0\x00bucket_xar\0\xf8\x02\xf7\x43\xfb\xe3\
        entry_ptr(entity_entry)\0\xe3xid\0\x00ent_mode\0\x00\
        start_vtx\0\xf6end_vtx\0\xf6center_vtx\0\xe1pers_attribs\0\x00\
        \xf2\xf7\x45\xe2\xf7\x44\x00\xe3\
        \x1b\x00\x51\x52\xe1\x00\xf4\x04\xf7\x42\xe2";
    let table = crate::feature::definitions::trim_entity_table(payload, 0, payload.len())
        .expect("trim entity table");
    assert!(table.has_complete_bucket_frame());

    // Trailing structural tokens after e3 that end in 0 must not count as a row.
    let mut with_structural = payload.to_vec();
    with_structural.extend_from_slice(b"\xe3\xf4\x04\xf7\x42\xf6\x00\xe3\x01\xf7\x02\x03\xf6\x00");
    let table =
        crate::feature::definitions::trim_entity_table(&with_structural, 0, with_structural.len())
            .expect("trim entity table with trailing structural bytes");
    assert!(table.has_complete_bucket_frame());
    assert_eq!(table.buckets[0].decoded_entry_count, Some(2));

    // A framed positional entry with xid 0 or f6 vertices still counts toward
    // the bucket frame even though trim_entity_rows skips it.
    let framed_null = b"ent_tab\0\xf1\xf8\x01\xf7\x42\xfb\xe2\
        chains\0\xf8\x01\xf7\x42\xfb\xe2\
        bucket_index\0\x00bucket_xar\0\xf8\x02\xf7\x43\xfb\xe3\
        entry_ptr(entity_entry)\0\xe3xid\0\x00ent_mode\0\x00\
        start_vtx\0\xf6end_vtx\0\xf6center_vtx\0\xe1pers_attribs\0\x00\
        \xf2\xf7\x45\xe2\xf7\x44\x00\xe3\
        \x00\x00\xf6\xf6\xe1\x00\xf4\x04\xf7\x42\xe2";
    let table = crate::feature::definitions::trim_entity_table(framed_null, 0, framed_null.len())
        .expect("trim entity table with framed null row");
    assert!(table.has_complete_bucket_frame());
    assert_eq!(table.buckets[0].decoded_entry_count, Some(2));
    assert!(table.rows.is_empty());

    let mut cursor = 0;
    let slots = crate::feature::definitions::segment_slots(&[0xe1, 0x07], &mut cursor, 2)
        .expect("segment slots should treat e1 as null");
    assert_eq!(slots[0], None);
    assert_eq!(slots[1], Some(7));
}

#[test]
fn trim_entity_table_reads_named_prototype_with_nonzero_xid() {
    let payload = b"ent_tab\0\xf1\xf8\x01\xf7\x42\xfb\xe2\
        chains\0\xf8\x01\xf7\x42\xfb\xe2\
        bucket_index\0\x00bucket_xar\0\xf8\x02\xf7\x43\xfb\xe3\
        entry_ptr(entity_entry)\0\xe3xid\0\x2aent_mode\0\x00\
        start_vtx\0\x01end_vtx\0\x02center_vtx\0\xf6pers_attribs\0\x00\
        \xf2\xf7\x45\xe2\xf7\x44\x00\xe3\
        \x1b\x00\x51\x52\xf6\x00\xf4\x04\xf7\x42\xe2";
    let table = crate::feature::definitions::trim_entity_table(payload, 0, payload.len())
        .expect("trim entity table");
    assert!(table.has_complete_bucket_frame());
    assert_eq!(table.rows.len(), 2);
    assert_eq!(table.rows[0].external_id, 42);
    assert_eq!(table.rows[0].vertices, [1, 2]);
    assert_eq!(table.rows[1].external_id, 0x1b);
}
