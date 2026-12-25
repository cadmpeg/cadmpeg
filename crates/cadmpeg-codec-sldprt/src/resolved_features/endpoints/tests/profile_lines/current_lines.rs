//! Current compact profile-line records.

use super::roster_marker;
use crate::resolved_features::endpoints::{
    coordinate_roster_endpoint_offset, current_compact_104_indexed_line_endpoint_indices,
    current_compact_104_profile_line, current_direct_92_profile_line_endpoint_indices,
    roster_curve_endpoint_markers,
};
use crate::resolved_features::SKETCH_MARKER;
use crate::test_support::sketch_records::marker_payload;
use cadmpeg_test_support::bytes::set_fields;

#[test]
fn current_compact_104_line_indexes_coordinate_markers() {
    let mut payload = marker_payload(SKETCH_MARKER, 104 + SKETCH_MARKER.len());
    set_fields(
        &mut payload,
        "@17 u32:2 @23 05 00 01 00 01 00 01 00 00 00 80 bf 00 00 04 00 @48 f64:1.0 @64 u16:7 \
             u16:2 u32:1 f64:-1.0 @88 00 00 01 00 @100 u32:1",
    );
    payload[104..].copy_from_slice(SKETCH_MARKER);

    assert_eq!(
        current_compact_104_indexed_line_endpoint_indices(&payload, 0),
        Some([8, 3])
    );
    assert_eq!(coordinate_roster_endpoint_offset(&payload, 0), Some(64));

    payload[100..104].fill(0);
    assert_eq!(
        current_compact_104_indexed_line_endpoint_indices(&payload, 0),
        None
    );
}

#[test]
fn current_compact_84_line_falls_back_to_zero_based_point_roster() {
    let mut payload = marker_payload(SKETCH_MARKER, 84 + SKETCH_MARKER.len());
    set_fields(
        &mut payload,
        "@23 05 00 01 00 01 00 01 00 00 00 80 bf 00 00 04 00 @48 f64:1.0 @58 u16:1 u32:1 \
             f64:-1.0 @80 u32:2",
    );
    payload[84..].copy_from_slice(SKETCH_MARKER);

    let entity = |id: &str, offset, object_index, coordinates_m| {
        roster_marker(id, "sketch", offset, coordinates_m).with_test_identity(object_index, None)
    };
    let curve = entity("curve", 0, Some(1), None);
    let first = entity("first", 10, Some(10), Some([0.0, 0.0]));
    let second = entity("second", 20, Some(11), Some([1.0, 0.0]));
    let markers = [&curve, &first, &second];

    assert_eq!(coordinate_roster_endpoint_offset(&payload, 0), Some(56));
    assert_eq!(
        roster_curve_endpoint_markers(&payload, &curve, &markers)
            .iter()
            .map(|endpoint| endpoint.id())
            .collect::<Vec<_>>(),
        ["first", "second"]
    );

    payload.resize(96 + SKETCH_MARKER.len(), 0);
    payload[72..82].fill(0);
    payload[82..84].copy_from_slice(&2u16.to_le_bytes());
    payload[84..88].fill(0);
    payload[88..92].copy_from_slice(&2u32.to_le_bytes());
    payload[92..96].copy_from_slice(&1u32.to_le_bytes());
    payload[96..].copy_from_slice(SKETCH_MARKER);
    assert_eq!(coordinate_roster_endpoint_offset(&payload, 0), Some(56));
    assert_eq!(
        roster_curve_endpoint_markers(&payload, &curve, &markers)
            .iter()
            .map(|endpoint| endpoint.id())
            .collect::<Vec<_>>(),
        ["first", "second"]
    );

    payload.resize(104 + SKETCH_MARKER.len(), 0);
    payload[72..76].copy_from_slice(&1i32.to_le_bytes());
    payload[76..78].copy_from_slice(&2u16.to_le_bytes());
    for relative in [78, 82, 86, 90] {
        payload[relative..relative + 4].copy_from_slice(&(-2i32).to_le_bytes());
    }
    payload[94..96].fill(0);
    payload[96..104].copy_from_slice(&[2, 0, 0, 0, 3, 0, 0, 0]);
    payload[104..].copy_from_slice(SKETCH_MARKER);
    assert_eq!(coordinate_roster_endpoint_offset(&payload, 0), Some(56));
    assert_eq!(
        roster_curve_endpoint_markers(&payload, &curve, &markers)
            .iter()
            .map(|endpoint| endpoint.id())
            .collect::<Vec<_>>(),
        ["first", "second"]
    );
}

#[test]
fn current_compact_104_profile_record_is_a_line() {
    let mut payload = marker_payload(SKETCH_MARKER, 104 + SKETCH_MARKER.len());
    set_fields(
        &mut payload,
        "@17 u32:2 @23 04 00 02 00 01 00 01 00 00 00 80 bf 00 00 04 00 @48 f64:1.0 u16:4 \
             u16:6 u32:1 f64:-1.0 u32:1",
    );
    for relative in [78, 82, 86, 90] {
        payload[relative..relative + 4].copy_from_slice(&(-2i32).to_le_bytes());
    }
    payload[96..100].copy_from_slice(&2u32.to_le_bytes());
    payload[100..104].copy_from_slice(&2u32.to_le_bytes());
    payload[104..].copy_from_slice(SKETCH_MARKER);

    assert!(current_compact_104_profile_line(&payload, 0));

    payload[100..104].copy_from_slice(&3u32.to_le_bytes());
    assert!(!current_compact_104_profile_line(&payload, 0));
}

#[test]
fn current_direct_92_profile_line_uses_point_object_ids() {
    let mut payload = marker_payload(SKETCH_MARKER, 92 + SKETCH_MARKER.len());
    set_fields(
        &mut payload,
        "@17 u32:2 @23 04 00 02 00 01 00 01 00 00 00 80 bf 00 00 04 00 @48 f64:1.0 @64 u16:6 \
             u16:9 u32:1 f64:-1.0 @84 u32:1 u32:6",
    );
    payload[92..].copy_from_slice(SKETCH_MARKER);

    assert_eq!(
        current_direct_92_profile_line_endpoint_indices(&payload, 0),
        Some([6, 9])
    );

    payload[88..92].fill(0);
    assert_eq!(
        current_direct_92_profile_line_endpoint_indices(&payload, 0),
        None
    );
}
