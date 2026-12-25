// SPDX-License-Identifier: Apache-2.0

use super::{reconciled_points, trim_vertex_corner, unguessed_row};
use crate::feature::definitions::order_table;
use crate::feature::definitions::positional_order_table;
use crate::feature::definitions::positional_trim_entity_table;
use crate::feature::definitions::positional_trim_vertex_table;
use crate::feature::definitions::test_support::with_points;
use crate::feature::definitions::trim_buckets;
use crate::feature::definitions::trim_vertex_entry;
use crate::feature::definitions::{
    trim_table_header, FeatureOrderRow, FeatureSectionPoint, FeatureSegment, FeatureSegmentKind,
    FeatureSegmentTable, FeatureVariableRow, FeatureVariableTable, ScalarLane, TrimEntityKind,
    TrimEntryKind, TrimTableClasses, TrimTableHeader, VariableType,
};
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::units::FinitePoint2;

/// The class identifiers these payloads give an `ent_tab`.
const ENTITY_CLASSES: TrimTableClasses = TrimTableClasses {
    table: 66,
    bucket: 67,
    entry: 67,
};

/// The class identifiers these payloads give a `vert_tab`.
const VERTEX_CLASSES: TrimTableClasses = TrimTableClasses {
    table: 68,
    bucket: 69,
    entry: 69,
};

/// The class identifiers these payloads give a bucketed table whose entries have their own class.
const BUCKET_CLASSES: TrimTableClasses = TrimTableClasses {
    table: 66,
    bucket: 67,
    entry: 68,
};

#[test]
fn positional_trim_entity_table_decodes_without_segments() {
    let payload = b"prefix\xf8\x07\xf7\x42\xfb\xe2\xf7\x43\x00\xe3\
            \x09\x00\x03\x04\xf6\x00\
            \xf4\x04\xf7\x42\xe2\x01\xf8\x13\xf7\x44\xfb\xe2";
    let entities =
        positional_trim_entity_table(payload, 0, payload.len(), ENTITY_CLASSES, Some(68))
            .expect("positional ent_tab");

    assert_eq!(entities.declared_count, Some(7));
    assert_eq!(entities.entity_ref, Some(66));
    assert_eq!(entities.entry_ref, Some(67));
    assert_eq!(entities.solved_external_ids, vec![9]);
    assert_eq!(entities.rows[0].vertices, [3, 4]);
    assert_eq!(entities.rows[0].kind, TrimEntityKind::Line);
}

#[test]
fn positional_trim_entity_table_retains_an_empty_extent() {
    let payload = b"prefix\xf8\x00\xf7\x42\xfb\xe2\
            \xf8\x01\xf7\x44\xfb\xe2";

    let entities =
        positional_trim_entity_table(payload, 0, payload.len(), ENTITY_CLASSES, Some(68))
            .expect("empty positional ent_tab");

    assert_eq!(entities.declared_count, Some(0));
    assert_eq!(entities.entity_ref, Some(66));
    assert_eq!(entities.entry_ref, Some(67));
    assert!(entities.rows.is_empty());
    assert!(entities.solved_external_ids.is_empty());
}

#[test]
fn positional_trim_entity_table_withholds_rows_without_the_entry_class() {
    let payload = b"prefix\xf8\x01\xf7\x42\xfb\xe2\
            \x00\xe3\x09\x00\x03\x04\xf6\x00";

    let entities = positional_trim_entity_table(payload, 0, payload.len(), ENTITY_CLASSES, None)
        .expect("positional ent_tab header");

    assert_eq!(entities.declared_count, Some(1));
    assert!(entities.rows.is_empty());
    assert!(entities.solved_external_ids.is_empty());
}

#[test]
fn positional_order_table_replays_prototype_and_following_rows() {
    let payload = b"prefix\xf8\x03\xf7\x42\xfb\xe2\xf7\x43\
            \x09\x01\x00\xf1\xf7\x42\xe2\
            \x0a\x02\x01\xe2\x0b\x03\x00";

    let order =
        positional_order_table(payload, 0, payload.len(), 66).expect("positional order_table");

    assert_eq!(order.declared_count, 3);
    assert!(order.has_prototype);
    assert!(order.is_complete());
    assert_eq!(order.entity_ref, Some(66));
    assert_eq!(order.rows.len(), 2);
    assert_eq!(order.rows[0].external_id, 10);
    assert_eq!(order.rows[0].internal_id, 2);
    assert_eq!(order.rows[0].bitmask, 1);
    assert_eq!(order.rows[1].external_id, 11);
    assert_eq!(order.internal_id(10), Some(2));
    assert_eq!(order.external_id(2), Some(10));

    let mut duplicate_external = order.clone();
    duplicate_external.declared_count += 1;
    duplicate_external.rows.push(FeatureOrderRow {
        external_id: 10,
        internal_id: 4,
        bitmask: 0,
        offset: 20,
    });
    assert_eq!(duplicate_external.internal_id(10), None);
    assert_eq!(duplicate_external.external_id(2), None);
    let mut duplicate_internal = order;
    duplicate_internal.declared_count += 1;
    duplicate_internal.rows.push(FeatureOrderRow {
        external_id: 12,
        internal_id: 2,
        bitmask: 0,
        offset: 21,
    });
    assert_eq!(duplicate_internal.external_id(2), None);
    assert_eq!(duplicate_internal.internal_id(10), None);
}

#[test]
fn named_order_table_replays_prototype_and_following_rows() {
    let payload = b"order_table\0\xf8\x03\xf7\x42\xfb\xe2\
            \xe0\x01ext_id\0\x09\xe0\x01int_id\0\x01\
            \xe0\x01bitmask\0\x00\xf1\xf7\x42\xe2\
            \x0a\x02\x01\xe2\x0b\x03\x00";

    let order = order_table(payload, 0, payload.len()).expect("named order_table");

    assert_eq!(order.declared_count, 3);
    assert!(order.has_prototype);
    assert!(order.is_complete());
    assert_eq!(order.entity_ref, Some(66));
    assert_eq!(order.rows.len(), 2);
    assert_eq!(order.external_id(2), Some(10));
    assert_eq!(order.internal_id(11), Some(3));
}

#[test]
fn order_tables_retain_extents_without_decoded_rows() {
    let named = b"order_table\0\xf8\x02\xf7\x42\xfb\xe2\xf1\xf7\x42\xe2";
    let order = order_table(named, 0, named.len()).expect("named order_table header");
    assert_eq!(order.declared_count, 2);
    assert!(!order.has_prototype);
    assert!(!order.is_complete());
    assert_eq!(order.entity_ref, Some(66));
    assert!(order.rows.is_empty());

    let positional = b"\xf8\x02\xf7\x42\xfb\xe2";
    let order = positional_order_table(positional, 0, positional.len(), 66)
        .expect("positional order_table header");
    assert_eq!(order.declared_count, 2);
    assert!(!order.has_prototype);
    assert!(!order.is_complete());
    assert_eq!(order.entity_ref, Some(66));
    assert!(order.rows.is_empty());
}

#[test]
fn incomplete_order_tables_do_not_resolve_identifiers() {
    let named = b"order_table\0\xf8\x02\xf7\x42\xfb\xe2\
            \xf1\xf7\x42\xe2\x0a\x02\x00";
    let order = order_table(named, 0, named.len()).expect("named order_table");
    assert_eq!(order.rows.len(), 1);
    assert!(!order.is_complete());
    assert_eq!(order.internal_id(10), None);
    assert_eq!(order.external_id(2), None);

    let positional = b"\xf8\x02\xf7\x42\xfb\xe2";
    let order = positional_order_table(positional, 0, positional.len(), 66)
        .expect("positional order_table");
    assert!(!order.is_complete());
    assert_eq!(order.internal_id(10), None);
}

#[test]
fn positional_trim_vertex_table_is_independent_of_entity_rows() {
    let payload = b"prefix\xf8\x13\xf7\x44\xfb\xe2\xf7\x45\
            \x01\x02\x03\x00\xe2";
    let vertices =
        positional_trim_vertex_table(payload, 0, payload.len(), VERTEX_CLASSES, None, None)
            .expect("positional vert_tab");

    assert_eq!(vertices.declared_count, Some(19));
    assert_eq!(vertices.entity_ref, Some(68));
    assert_eq!(vertices.entry_ref, Some(69));
    assert_eq!(vertices.rows.len(), 1);
    assert_eq!(vertices.rows[0].vertex_id, 3);
    assert_eq!(vertices.rows[0].entities, [1, 2]);
}

#[test]
fn positional_trim_vertex_table_retains_an_empty_extent() {
    let payload = b"prefix\xf8\x00\xf7\x44\xfb\xe2";

    let vertices =
        positional_trim_vertex_table(payload, 0, payload.len(), VERTEX_CLASSES, None, None)
            .expect("empty positional vert_tab");

    assert_eq!(vertices.declared_count, Some(0));
    assert_eq!(vertices.entity_ref, Some(68));
    assert_eq!(vertices.entry_ref, Some(69));
    assert!(vertices.rows.is_empty());
}

#[test]
fn trim_vertex_uses_unique_shared_point_for_mixed_curves() {
    let segment = |kind, external_id| FeatureSegment {
        kind,
        directions: [None; 3],
        center_id: matches!(kind, FeatureSegmentKind::Arc(_)).then_some(4),
        arc_orientation: matches!(kind, FeatureSegmentKind::Arc(_)).then_some(0),
        vertical_horizontal: None,
        radius_ref: None,
        radius2_ref: None,
        external_id,
        body: Vec::new(),
        offset: 0,
    };
    let segments = FeatureSegmentTable {
        declared_count: 2,
        has_elided_prototype: false,
        entity_ref: None,
        rows: (vec![
            segment(FeatureSegmentKind::Line([1, 2]), 9),
            segment(FeatureSegmentKind::Arc([2, 3]), 10),
        ])
        .into_iter()
        .map(crate::feature::segment_rows::SegmentRow::Ordinary)
        .collect(),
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
            point_id: 2,
            u: Some(3.0),
            v: Some(4.0),
        }],
    );

    assert_eq!(
        trim_vertex_corner(&[9, 10], Some(&segments), Some(&variables)),
        FinitePoint2::new(Point2::new(3.0, 4.0))
    );

    let mut incomplete_segments = segments.clone();
    incomplete_segments.declared_count += 1;
    assert!(!incomplete_segments.is_complete());
    assert!(incomplete_segments.segment(9).is_none());
    assert_eq!(
        incomplete_segments.unique_segment(9),
        Some(&segments.rows.ordinary().cloned().collect::<Vec<_>>()[0])
    );
    assert_eq!(
        trim_vertex_corner(&[9, 10], Some(&incomplete_segments), Some(&variables)),
        FinitePoint2::new(Point2::new(3.0, 4.0))
    );

    let mut duplicate_segments = segments.clone();
    duplicate_segments
        .rows
        .insert(crate::feature::segment_rows::SegmentRow::Ordinary(
            segments.rows.ordinary().cloned().collect::<Vec<_>>()[0].clone(),
        ));
    assert!(duplicate_segments.segment(9).is_none());
    assert!(trim_vertex_corner(&[9, 10], Some(&duplicate_segments), Some(&variables)).is_none());

    let mut duplicate_points = variables.clone();
    duplicate_points.rows.extend(variables.rows.clone());
    duplicate_points.declared_count += variables.declared_count;
    assert_eq!(
        reconciled_points(&duplicate_points).0.get(&2),
        Some(&[Some(3.0), Some(4.0)])
    );
    assert_eq!(
        trim_vertex_corner(&[9, 10], Some(&segments), Some(&duplicate_points)),
        FinitePoint2::new(Point2::new(3.0, 4.0))
    );
    duplicate_points.rows[2].value = ScalarLane::Value(5.0);
    assert!(reconciled_points(&duplicate_points).1.contains(&2));
    assert!(trim_vertex_corner(&[9, 10], Some(&segments), Some(&duplicate_points)).is_none());
    let row = |variable_type, value, offset| unguessed_row(variable_type, 2, value, offset);
    let mut repeated_raw = variables.clone();
    repeated_raw.rows = vec![row(1, 3.0, 30), row(1, 3.0, 31), row(2, 4.0, 32)];
    assert_eq!(
        reconciled_points(&repeated_raw).0.get(&2),
        Some(&[Some(3.0), Some(4.0)])
    );
    repeated_raw.rows[1].value = ScalarLane::Value(5.0);
    assert!(reconciled_points(&repeated_raw).1.contains(&2));
}

#[test]
fn trim_intersection_resolves_the_shared_point() {
    let segment = |external_id, points| FeatureSegment {
        kind: FeatureSegmentKind::Line(points),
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
    let segments = FeatureSegmentTable {
        declared_count: 2,
        has_elided_prototype: false,
        entity_ref: None,
        rows: vec![segment(9, [1, 2]), segment(10, [2, 3])]
            .into_iter()
            .map(crate::feature::segment_rows::SegmentRow::Ordinary)
            .collect(),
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
            point_id: 2,
            u: Some(3.0),
            v: Some(4.0),
        }],
    );
    assert_eq!(
        trim_vertex_corner(&[9, 10], Some(&segments), Some(&variables)),
        FinitePoint2::new(Point2::new(3.0, 4.0))
    );
}

#[test]
fn trim_vertex_intersection_resolves_settled_carrier_pairs() {
    let segment = |kind, center_id, radius_ref, external_id| FeatureSegment {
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
        has_elided_prototype: false,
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
fn trim_vertex_intersection_requires_complete_pairwise_junctions() {
    let segment = |point_ids, external_id| FeatureSegment {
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
    let segments = FeatureSegmentTable {
        declared_count: 3,
        has_elided_prototype: false,
        entity_ref: None,
        rows: (vec![segment([1, 2], 9), segment([3, 4], 10), segment([5, 6], 11)])
            .into_iter()
            .map(crate::feature::segment_rows::SegmentRow::Ordinary)
            .collect(),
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
        vec![
            FeatureSectionPoint {
                point_id: 1,
                u: Some(-1.0),
                v: Some(-1.0),
            },
            FeatureSectionPoint {
                point_id: 2,
                u: Some(1.0),
                v: Some(1.0),
            },
            FeatureSectionPoint {
                point_id: 3,
                u: Some(-1.0),
                v: Some(1.0),
            },
            FeatureSectionPoint {
                point_id: 4,
                u: Some(1.0),
                v: Some(-1.0),
            },
            FeatureSectionPoint {
                point_id: 5,
                u: Some(0.0),
                v: Some(-2.0),
            },
            FeatureSectionPoint {
                point_id: 6,
                u: Some(0.0),
                v: Some(2.0),
            },
        ],
    );
    assert_eq!(
        trim_vertex_corner(&[9, 10, 11], Some(&segments), Some(&variables)),
        FinitePoint2::new(Point2::new(0.0, 0.0))
    );

    let mut incomplete = variables.clone();
    incomplete.declared_count = 1;
    assert!(trim_vertex_corner(&[9, 10, 11], Some(&segments), Some(&incomplete)).is_none());
}

#[test]
fn trim_vertex_template_identifies_table_and_entry_classes() {
    let payload = b"vert_tab\0\xf8\x13\xf7\x44\xfb\xe2\
            attrs\0\xf1\xf7\x46\xe3bucket_xar\0\xf8\x01\xf7\x46\xfb\xe3\
            \xf7\x45\x09\x0a\x03\x00";

    assert_eq!(
        trim_table_header(payload, b"vert_tab\0", 0, payload.len()),
        Some(TrimTableHeader {
            declared_count: 19,
            classes: TrimTableClasses {
                table: 68,
                bucket: 70,
                entry: 69,
            },
        })
    );
}

#[test]
fn trim_buckets_require_the_complete_declared_sequence_and_counts() {
    let payload = b"bucket_index\0\x00bucket_xar\0\xf8\x01\xf7\x43\xfb\xe3\
            \xf7\x44\x09\x0a\x03\x00\xe2\x01\xf8\x01\xf7\x43\xfb\xe3\
            \xf7\x44\x09\x0a\x03\x00\xe2\x02\xf1\xf7\x42\xe2\x03\xe2\
            \x04\xf0\xf7\x43\xf8\x01\xf7\x43\xfb\xe3\xf7\x44\x0b\x0c\
            \x05\x00\xe2\x05\xf8\x01\xf7\x43\xfb\xe3\xf7\x44\x0d\x0e\
            \x06\x00\xe2\x06\xe0\x00next\0";
    let header = TrimTableHeader {
        declared_count: 7,
        classes: BUCKET_CLASSES,
    };

    assert_eq!(
        trim_buckets(payload, 0, payload.len(), header, TrimEntryKind::Vertex)
            .iter()
            .map(|bucket| (
                bucket.index,
                bucket.declared_entry_count,
                bucket.decoded_entry_count
            ))
            .collect::<Vec<_>>(),
        (0..7)
            .zip([1, 1, 0, 0, 1, 1, 0])
            .map(|(index, count)| (index, count, Some(count)))
            .collect::<Vec<_>>()
    );
    let truncated = payload
        .windows(2)
        .position(|bytes| bytes == [0xe2, 0x06])
        .expect("last bucket index");
    assert_eq!(
        trim_buckets(payload, 0, truncated, header, TrimEntryKind::Vertex)
            .iter()
            .map(|bucket| bucket.index)
            .collect::<Vec<_>>(),
        (0..6).collect::<Vec<_>>()
    );
}

#[test]
fn trim_bucket_completeness_rejects_missing_and_extra_vertex_entries() {
    let header = TrimTableHeader {
        declared_count: 1,
        classes: BUCKET_CLASSES,
    };
    let missing = b"bucket_index\0\x00bucket_xar\0\xf8\x02\xf7\x43\xfb\xe3\
            \xf7\x44\x01\x02\x03\x00\xe0";
    let buckets = trim_buckets(missing, 0, missing.len(), header, TrimEntryKind::Vertex);
    assert_eq!(buckets[0].declared_entry_count, 2);
    assert_eq!(buckets[0].decoded_entry_count, Some(1));
    assert!(!buckets[0].is_complete());

    let extra = b"bucket_index\0\x00bucket_xar\0\xf8\x01\xf7\x43\xfb\xe3\
            \xf7\x44\x01\x02\x03\x00\xe3\x04\x05\x06\x00\xe0";
    let buckets = trim_buckets(extra, 0, extra.len(), header, TrimEntryKind::Vertex);
    assert_eq!(buckets[0].declared_entry_count, 1);
    assert_eq!(buckets[0].decoded_entry_count, Some(2));
    assert!(!buckets[0].is_complete());
}

#[test]
fn trim_vertex_entries_retain_variable_incident_entity_counts() {
    let counted = b"\xf8\x03\x0a\x0b\x0c\x07\x00";
    assert_eq!(
        trim_vertex_entry(counted, 0, counted.len()),
        Some((vec![10, 11, 12], 7, counted.len()))
    );
    let direct = b"\x0a\x0b\x0c\x07\x00";
    assert_eq!(
        trim_vertex_entry(direct, 0, direct.len()),
        Some((vec![10, 11, 12], 7, direct.len()))
    );
}

#[test]
fn trim_entity_bucket_counts_the_named_prototype_and_complete_bodies() {
    let payload = b"bucket_index\0\x00bucket_xar\0\xf8\x02\xf7\x43\xfb\xe3\
            entry_ptr(entity_entry)\0\xe3xid\0\x00ent_mode\0\x00start_vtx\0\xf6\
            end_vtx\0\xf6center_vtx\0\xf6pers_attribs\0\x00\
            \xf4\x04\xf7\x42\xe2\xe3\
            \x09\x00\x03\x04\xf6\x00\xe0";
    let header = TrimTableHeader {
        declared_count: 1,
        classes: BUCKET_CLASSES,
    };
    let buckets = trim_buckets(payload, 0, payload.len(), header, TrimEntryKind::Entity);
    assert_eq!(buckets[0].decoded_entry_count, Some(2));
    assert!(buckets[0].is_complete());

    let truncated = payload.len() - 2;
    let buckets = trim_buckets(payload, 0, truncated, header, TrimEntryKind::Entity);
    assert_eq!(buckets[0].decoded_entry_count, Some(1));
    assert!(!buckets[0].is_complete());
}

#[test]
fn a_bucket_that_states_no_decoded_entry_count_is_not_complete() {
    // `None` states that the scan decoded more entries than the stored `u32`
    // count can be compared against, so the bucket states no completeness.
    let unstatable = crate::feature::definitions::FeatureTrimBucket {
        index: 0,
        declared_entry_count: 2,
        decoded_entry_count: None,
        offset: 0,
    };
    assert!(!unstatable.is_complete());

    let complete = crate::feature::definitions::FeatureTrimBucket {
        decoded_entry_count: Some(2),
        ..unstatable.clone()
    };
    assert!(complete.is_complete());

    let short = crate::feature::definitions::FeatureTrimBucket {
        decoded_entry_count: Some(1),
        ..unstatable
    };
    assert!(!short.is_complete());
}

#[test]
fn trim_buckets_decode_one_vertex_bucket() {
    let payload = b"bucket_index\0\x00bucket_xar\0\xf8\x01\xf7\x43\xfb\xe3\
            \xf7\x44\x01\x02\x03\x00\xe0";
    let header = TrimTableHeader {
        declared_count: 1,
        classes: BUCKET_CLASSES,
    };
    assert_eq!(
        trim_buckets(payload, 0, payload.len(), header, TrimEntryKind::Vertex).len(),
        1
    );
}

#[test]
fn named_and_positional_order_tables_decode_one_row() {
    let named = b"order_table\0\xf8\x02\xf7\x42\xfb\xe2\
            \xe0\x01ext_id\0\x09\xe0\x01int_id\0\x01\
            \xe0\x01bitmask\0\x00\xf1\xf7\x42\xe2\x0a\x02\x01";
    let replay = b"prefix\xf8\x02\xf7\x42\xfb\xe2\xf7\x43\
            \x09\x01\x00\xf1\xf7\x42\xe2\x0a\x02\x01";
    let named = order_table(named, 0, named.len()).expect("one named order table");
    let positional =
        positional_order_table(replay, 0, replay.len(), 66).expect("one positional order table");
    assert_eq!(named.rows.len(), 1);
    assert_eq!(positional.rows.len(), 1);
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
fn order_tables_accept_prototype_declared_null_rg_ref_id() {
    let rows = b"\x0a\x02\x01\xf6\xe2\x0b\x03\x00\xf6\xe0\x01next\0";
    for table in reference_order_tables(Some(b"\xf6"), rows) {
        assert!(table.has_prototype);
        assert!(table.is_complete());
        assert_eq!(table.declared_count, 3);
        assert_eq!(table.rows.len(), 2);
        assert_eq!(table.rows[0].bitmask, 1);
        assert_eq!(table.rows[1].bitmask, 0);
        assert_eq!(table.internal_id(10), Some(2));
        assert_eq!(table.external_id(3), Some(11));
    }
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
            assert_eq!(table.rows.len(), count);
            assert_eq!(table.internal_id(10), Some(2));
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
            assert!(table.has_prototype);
            assert!(!table.is_complete());
            assert_eq!(table.rows.len(), 1);
            assert_eq!(table.rows[0].external_id, 10);
            assert_eq!(table.internal_id(10), None);
            assert_eq!(table.external_id(2), None);
        }
    }
}

#[test]
fn order_tables_do_not_assign_nonnull_rg_ref_id_semantics() {
    for reference in [b"\x01".as_slice(), b"\x80\x80", b"\xf5"] {
        for table in
            reference_order_tables(Some(reference), b"\x0a\x02\x01\xf6\xe2\x0b\x03\x00\xf6")
        {
            assert!(!table.is_complete());
            assert_eq!(table.internal_id(10), None);
            assert_eq!(table.external_id(3), None);
        }
    }
}

#[test]
fn order_tables_do_not_infer_a_reference_slot_without_its_prototype() {
    for table in reference_order_tables(None, b"\x0a\x02\x01\xe2\x0b\x03\x00\xf6") {
        assert!(table.has_prototype);
        assert!(!table.is_complete());
        assert_eq!(table.rows.len(), 1);
        assert_eq!(table.internal_id(10), None);
    }
}

#[test]
fn named_first_bucket_retains_its_positional_trim_entity() {
    let payload =
        crate::feature::definitions::test_support::named_trim_tables(27, [81, 82], [27, 28]);
    let table = crate::feature::definitions::trim_entity_table(&payload, 0, payload.len())
        .expect("named trim table");
    assert!(table.has_complete_bucket_frame());
    assert_eq!(table.rows.len(), 1);
    assert_eq!(table.rows[0].external_id, 27);
    assert_eq!(table.rows[0].vertices, [81, 82]);
    assert_eq!(table.rows[0].kind, TrimEntityKind::Line);
    assert_eq!(table.solved_external_ids, vec![27]);
}

#[test]
fn named_trim_vertex_retains_its_incident_entities() {
    let payload =
        crate::feature::definitions::test_support::named_trim_tables(27, [81, 82], [27, 28]);
    let table =
        crate::feature::definitions::trim_vertex_table(&payload, 0, payload.len(), None, None)
            .expect("named vertex table");
    assert!(table.has_complete_bucket_frame());
    assert_eq!(table.rows.len(), 2);
    assert_eq!(table.rows[0].vertex_id, 81);
    assert_eq!(table.rows[0].entities, [27, 28]);
    assert!(table.rows[0].section_coordinates.is_none());
}

#[test]
fn named_trim_vertex_resolves_a_shared_point_only_with_unique_segments() {
    let payload =
        crate::feature::definitions::test_support::named_trim_tables(27, [81, 82], [27, 28]);
    let segment = |external_id, point_ids| FeatureSegment {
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
            has_elided_prototype: false,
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
        )
        .expect("named vertex table");
        let expected = (!ambiguous).then_some(cadmpeg_ir::math::Point2::new(6.25, -3.5));
        assert_eq!(
            table.rows[0]
                .section_coordinates
                .map(cadmpeg_ir::units::FinitePoint2::get),
            expected
        );
    }
}
