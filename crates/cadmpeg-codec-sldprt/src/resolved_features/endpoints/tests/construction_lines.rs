//! Construction-line endpoint resolution tests.

use super::super::super::LEGACY_SKETCH_MARKER;
use crate::records::SketchInputKind;
use crate::resolved_features::endpoints::roster_curve_endpoint_markers;
use crate::test_support::sketch_records::{lane_marker, marker_payload};
use cadmpeg_test_support::bytes::set_fields;

#[test]
fn compact_84_construction_line_prefers_points_and_accepts_one_curve_marker() {
    let mut payload = marker_payload(LEGACY_SKETCH_MARKER, 84 + LEGACY_SKETCH_MARKER.len());
    set_fields(
        &mut payload,
        "@17 u32:2 @23 04 00 02 00 u16:2 @31 00 00 80 bf 00 00 0c 00 @48 f64:1.0 u16:7 u16:10 \
             @64 f64:-1.0 00 00 01 00 @80 u32:4",
    );
    payload[84..].copy_from_slice(LEGACY_SKETCH_MARKER);

    let entity = |id: &str, object_index, coordinates_m: Option<[f64; 2]>, kind| {
        lane_marker(id, "feature", 0, 0, kind, coordinates_m).with_test_identity(object_index, None)
    };
    let curve = entity("curve", Some(1), None, SketchInputKind::LineOrCircle);
    let point_impostor = entity(
        "point-impostor",
        Some(7),
        Some([2.0, 0.0]),
        SketchInputKind::LineOrCircle,
    );
    let first = entity("first", Some(7), Some([0.0, 0.0]), SketchInputKind::Point);
    let second = entity(
        "second-curve",
        Some(10),
        Some([1.0, 0.0]),
        SketchInputKind::LineOrCircle,
    );
    let markers = [&curve, &point_impostor, &first, &second];

    assert_eq!(
        roster_curve_endpoint_markers(&payload, &curve, &markers)
            .iter()
            .map(|marker| marker.id())
            .collect::<Vec<_>>(),
        ["first", "second-curve"]
    );

    let second_collision = entity(
        "second-curve-collision",
        Some(10),
        Some([1.0, 1.0]),
        SketchInputKind::LineOrCircle,
    );
    let ambiguous = [&curve, &point_impostor, &first, &second, &second_collision];
    assert!(roster_curve_endpoint_markers(&payload, &curve, &ambiguous).is_empty());
}
