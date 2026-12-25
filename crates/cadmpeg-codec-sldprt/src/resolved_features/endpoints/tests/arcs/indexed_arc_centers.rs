use crate::records::SketchInputKind;
use crate::resolved_features::endpoints::coordinate_roster_arc_center;
use crate::resolved_features::endpoints::current_indexed_arc_reverses_center_sweep;
use crate::resolved_features::endpoints::indexed_arc_uses_coordinate_center;
use crate::resolved_features::endpoints::legacy_compact_diameter_arc_center;
use crate::resolved_features::endpoints::unique_arc_center_marker;
use crate::resolved_features::typed_relations::current_undetailed_bounded_curve_is_line;
use crate::resolved_features::LEGACY_EXTENDED_SKETCH_MARKER;
use crate::resolved_features::LEGACY_SKETCH_MARKER;
use crate::resolved_features::SKETCH_MARKER;
use crate::test_support::sketch_records::{lane_marker, marker_payload};
use cadmpeg_ir::math::Point2;
use cadmpeg_test_support::bytes::set_fields;

const EPS_ARC_CENTER: f64 = 1.0e-8;

#[test]
fn indexed_arcs_use_one_equidistant_center_marker() {
    let mut payload = vec![0; 104 + LEGACY_EXTENDED_SKETCH_MARKER.len()];
    payload[..LEGACY_EXTENDED_SKETCH_MARKER.len()].copy_from_slice(LEGACY_EXTENDED_SKETCH_MARKER);
    set_fields(
        &mut payload,
        "@23 04 00 02 00 u16:1 @31 00 00 80 bf 00 00 04 00 @48 f64:1.0 @60 u32:1 f64:-1.0 \
             i32:1",
    );
    for offset in (78..94).step_by(4) {
        payload[offset..offset + 4].copy_from_slice(&(-2i32).to_le_bytes());
    }
    payload[104..].copy_from_slice(LEGACY_EXTENDED_SKETCH_MARKER);
    assert!(indexed_arc_uses_coordinate_center(&payload, 0));

    set_fields(
        &mut payload,
        "@23 05 00 01 00 @35 00 00 05 00 @56 u16:8 u16:10",
    );
    let entity = |id: String, offset, object_index, coordinates_m: Option<[f64; 2]>| {
        lane_marker(
            &id,
            "sketch",
            0,
            offset,
            SketchInputKind::Point,
            coordinates_m,
        )
        .with_test_identity(object_index, None)
    };
    let mut coordinates = (0..11)
        .map(|index| {
            entity(
                format!("point-{index}"),
                u64::from(index),
                Some(100 + index),
                Some([f64::from(index), f64::from(index)]),
            )
        })
        .collect::<Vec<_>>();
    coordinates[4] = coordinates[4].with_test_identity(Some(7), coordinates[4].local_id());
    coordinates[4].coordinates_m = cadmpeg_ir::units::FiniteVector::new([0.0, -0.02]);
    coordinates[8].coordinates_m = cadmpeg_ir::units::FiniteVector::new([-0.015, 0.02]);
    coordinates[10].coordinates_m = cadmpeg_ir::units::FiniteVector::new([0.015, 0.02]);
    let mut curve = entity("curve".into(), 0, Some(3), None);
    curve.reclassify(SketchInputKind::Arc);
    let markers = coordinates
        .iter()
        .chain(std::iter::once(&curve))
        .collect::<Vec<_>>();
    assert_eq!(
        coordinate_roster_arc_center(
            &payload,
            &curve,
            &markers,
            [&coordinates[8], &coordinates[10]]
        ),
        Some([0.0, -0.02])
    );

    let mut compact_84 = vec![0; 84 + LEGACY_EXTENDED_SKETCH_MARKER.len()];
    compact_84[..LEGACY_EXTENDED_SKETCH_MARKER.len()]
        .copy_from_slice(LEGACY_EXTENDED_SKETCH_MARKER);
    set_fields(
        &mut compact_84,
        "@23 04 00 02 00 01 00 u16:1 00 00 80 bf 00 00 04 00 @48 f64:1.0 0f 00 10 00 u32:1 \
             f64:-1.0 00 00 01 00 @80 u32:8",
    );
    compact_84[84..].copy_from_slice(LEGACY_EXTENDED_SKETCH_MARKER);
    assert!(indexed_arc_uses_coordinate_center(&compact_84, 0));
    compact_84[58..60].copy_from_slice(&15u16.to_le_bytes());
    assert!(!indexed_arc_uses_coordinate_center(&compact_84, 0));

    let mut current = vec![0; 92 + SKETCH_MARKER.len()];
    current[..SKETCH_MARKER.len()].copy_from_slice(SKETCH_MARKER);
    current[5..13].fill(0xff);
    set_fields(
        &mut current,
        "@13 00 00 80 bf u32:2 @23 04 00 02 00 u16:1 @31 00 00 80 bf 00 00 04 00 @48 f64:1.0 \
             @64 u16:1 u16:2 u32:1 f64:-1.0",
    );
    current[92..].copy_from_slice(SKETCH_MARKER);
    assert!(indexed_arc_uses_coordinate_center(&current, 0));
    assert!(current_undetailed_bounded_curve_is_line(&current, 0));
    let mut extended = current.clone();
    extended[..LEGACY_EXTENDED_SKETCH_MARKER.len()].copy_from_slice(LEGACY_EXTENDED_SKETCH_MARKER);
    assert!(indexed_arc_uses_coordinate_center(&extended, 0));
    assert!(current_undetailed_bounded_curve_is_line(&extended, 0));
    extended[23..27].copy_from_slice(&[0x05, 0x00, 0x01, 0x00]);
    assert!(indexed_arc_uses_coordinate_center(&extended, 0));
    assert!(current_undetailed_bounded_curve_is_line(&extended, 0));
    extended[..LEGACY_SKETCH_MARKER.len()].copy_from_slice(LEGACY_SKETCH_MARKER);
    assert!(!current_undetailed_bounded_curve_is_line(&extended, 0));
    let mut current_compact = current[..84].to_vec();
    set_fields(
        &mut current_compact,
        "@29 u16:1 @56 u16:1 u16:2 u32:1 f64:-1.0",
    );
    current_compact[72..84].fill(0);
    current_compact.extend_from_slice(SKETCH_MARKER);
    assert!(indexed_arc_uses_coordinate_center(&current_compact, 0));
    assert!(current_undetailed_bounded_curve_is_line(
        &current_compact,
        0
    ));
    let mut extended_compact = current_compact.clone();
    extended_compact[..LEGACY_EXTENDED_SKETCH_MARKER.len()]
        .copy_from_slice(LEGACY_EXTENDED_SKETCH_MARKER);
    extended_compact[84..].copy_from_slice(LEGACY_EXTENDED_SKETCH_MARKER);
    assert!(current_undetailed_bounded_curve_is_line(
        &extended_compact,
        0
    ));
    extended_compact[17..21].copy_from_slice(&0u32.to_le_bytes());
    extended_compact[23..27].copy_from_slice(&[0x05, 0x00, 0x01, 0x00]);
    assert!(current_undetailed_bounded_curve_is_line(
        &extended_compact,
        0
    ));
    current_compact[23..27].copy_from_slice(&[0x05, 0x00, 0x01, 0x00]);
    assert!(!indexed_arc_uses_coordinate_center(&current_compact, 0));
    let mut detailed = current.clone();
    detailed.resize(172, 0);
    set_fields(
        &mut detailed,
        "@97 ff ff ff ff 04 00 ff ff 00 00 80 bf @115 04 00 02 00 u16:2 @123 00 00 80 bf 00 \
             00 0c 00 @140 f64:1.0 @156 f64:-1.0",
    );
    assert!(!current_undetailed_bounded_curve_is_line(&detailed, 0));
    assert!(!current_indexed_arc_reverses_center_sweep(&current, 0));
    current[80..84].copy_from_slice(&[0x00, 0x00, 0x02, 0x00]);
    assert!(current_indexed_arc_reverses_center_sweep(&current, 0));
    current[17..21].copy_from_slice(&1u32.to_le_bytes());
    assert!(!indexed_arc_uses_coordinate_center(&current, 0));

    let start = Point2::new(1.0, 0.0);
    let end = Point2::new(0.0, 1.0);
    assert_eq!(
        unique_arc_center_marker(
            start,
            end,
            &[Point2::new(0.0, 0.0), Point2::new(4.0, 3.0)],
            EPS_ARC_CENTER
        ),
        Some(Point2::new(0.0, 0.0))
    );
    assert_eq!(
        unique_arc_center_marker(
            start,
            end,
            &[Point2::new(0.0, 0.0), Point2::new(0.5, 0.5)],
            EPS_ARC_CENTER
        ),
        None
    );
}

#[test]
fn compact_legacy_bounded_arc_uses_its_diameter_center_marker() {
    let mut payload = marker_payload(LEGACY_SKETCH_MARKER, 102);
    set_fields(
        &mut payload,
        "@17 u32:2 @23 05 00 01 00 01 00 @31 00 00 80 bf 00 00 04 00 @48 f64:1.0 04 00 00 00 \
             u32:1 f64:-1.0 i32:1 u16:5",
    );
    for relative in (78..94).step_by(4) {
        payload[relative..relative + 4].copy_from_slice(&(-2i32).to_le_bytes());
    }
    let marker = |id: &str, offset, kind, coordinates_m: Option<[f64; 2]>| {
        lane_marker(id, "profile", 0, offset, kind, coordinates_m)
    };
    let curve = marker("arc", 0, SketchInputKind::Arc, None);
    let start = marker("start", 1, SketchInputKind::Point, Some([1.0, 0.0]));
    let center = marker("center", 2, SketchInputKind::Point, Some([0.0, 0.0]));
    let end = marker("end", 3, SketchInputKind::Point, Some([-1.0, 0.0]));
    let off_axis = marker("handle", 4, SketchInputKind::Point, Some([0.0, 2.0]));
    let markers = [&start, &center, &end, &off_axis];

    assert_eq!(
        legacy_compact_diameter_arc_center(&payload, &curve, &markers, [&start, &end]),
        Some([0.0, 0.0])
    );
}
