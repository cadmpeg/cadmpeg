//! Indexed-curve trailer and arc-center tests.

use super::super::super::bindings::normalize_indexed_curve_entities;
use super::super::super::curves::compact_bounded_curve_tangent;
use super::super::super::markers::sketch_input_entities;
use super::super::super::selections::marker_local_links;
use super::super::super::typed_relations::{
    current_undetailed_bounded_curve_is_line, legacy_marker104_arc_endpoints,
};
use super::super::super::{
    CLASS_MARKER, LEGACY_EXTENDED_SKETCH_MARKER, LEGACY_SKETCH_MARKER, SKETCH_MARKER,
};
use crate::records::{FeatureInputLane, SketchInputEntity, SketchInputKind, SketchRelationKind};
use crate::resolved_features::endpoints::compact_indexed_curve_endpoint_indices;
use crate::resolved_features::endpoints::coordinate_roster_arc_center;
use crate::resolved_features::endpoints::coordinate_roster_endpoint_offset;
use crate::resolved_features::endpoints::current_long_full_circle_radial_index;
use crate::resolved_features::endpoints::current_wide_arc_direct_markers;
use crate::resolved_features::endpoints::equal_index_coordinate_roster_full_circle;
use crate::resolved_features::endpoints::extended_geometry_locus_construction_line_endpoint_indices;
use crate::resolved_features::endpoints::extended_profile_terminal_102_indexed_arc;
use crate::resolved_features::endpoints::extended_wide_construction_line_roster_indices;
use crate::resolved_features::endpoints::indexed_arc_uses_coordinate_center;
use crate::resolved_features::endpoints::legacy_compact_direct_endpoint_markers;
use crate::resolved_features::endpoints::legacy_compact_profile_line;
use crate::resolved_features::endpoints::legacy_direct_compact_selected_axis_endpoint_indices;
use crate::resolved_features::endpoints::legacy_long_profile_line_endpoint_indices;
use crate::resolved_features::endpoints::legacy_state_five_curve_endpoint_indices;
use crate::resolved_features::endpoints::legacy_terminal_profile_endpoint_offset;
use crate::resolved_features::endpoints::legacy_undetailed_profile_line;
use crate::resolved_features::endpoints::legacy_unlocated_geometry_handle;
use crate::resolved_features::endpoints::marker_is_selected_construction_line;
use crate::resolved_features::endpoints::roster_curve_endpoint_markers;
use crate::resolved_features::endpoints::wide_direct_line_endpoint_markers;
use crate::resolved_features::endpoints::wide_indexed_curve_endpoint_indices;
use crate::test_support::history::bare_lane;
use crate::test_support::sketch_records::{lane_marker, marker_payload};
use cadmpeg_test_support::bytes::set_fields;

const EPS_RADIUS: f64 = 1.0e-12;

#[test]
fn legacy_long_profile_line_uses_point_object_ids() {
    let mut payload = vec![0; 124];
    payload[..LEGACY_SKETCH_MARKER.len()].copy_from_slice(LEGACY_SKETCH_MARKER);
    payload[5..13].fill(0xff);
    set_fields(
        &mut payload,
        "@19 04 00 02 00 01 00 01 00 @31 u16:4 @42 u16:6 u16:8 u32:1 f64:-1.0 u32:1 u16:7",
    );
    for relative in [64, 68, 72, 76] {
        payload[relative..relative + 4].copy_from_slice(&(-2i32).to_le_bytes());
    }
    payload[120..124].copy_from_slice(&16u32.to_le_bytes());

    assert_eq!(
        legacy_long_profile_line_endpoint_indices(&payload, 0),
        Some([6, 8])
    );

    payload[120..124].fill(0);
    assert_eq!(legacy_long_profile_line_endpoint_indices(&payload, 0), None);
}

#[test]
fn current_long_full_circle_indexes_its_radial_point() {
    let mut payload = marker_payload(SKETCH_MARKER, 154);
    set_fields(
        &mut payload,
        "@17 u32:2 @23 05 00 01 00 01 00 01 00 00 00 80 bf 00 00 04 00 @48 f64:1.0 @64 01 00 \
             01 00 u32:1 f64:-1.0 u32:1",
    );
    for relative in [86, 90, 94, 98] {
        payload[relative..relative + 4].copy_from_slice(&(-2i32).to_le_bytes());
    }
    set_fields(
        &mut payload,
        "@134 u16:4 f1 80 00 00 00 00 f3 80 04 80 ff fe ff 02 44 00 31 00",
    );

    assert_eq!(current_long_full_circle_radial_index(&payload, 0), Some(1));

    payload[66..68].copy_from_slice(&2u16.to_le_bytes());
    assert_eq!(current_long_full_circle_radial_index(&payload, 0), None);
}

#[test]
fn extended_wide_construction_line_indexes_the_complete_marker_roster() {
    let mut payload = marker_payload(
        LEGACY_EXTENDED_SKETCH_MARKER,
        92 + LEGACY_EXTENDED_SKETCH_MARKER.len(),
    );
    set_fields(
        &mut payload,
        "@17 u32:2 @23 04 00 02 00 02 00 @31 00 00 80 bf 00 00 0c 00 @48 f64:1.0 @64 u16:14 \
             u16:15 @72 f64:-1.0 @84 u32:1 u32:5",
    );
    payload[92..].copy_from_slice(LEGACY_EXTENDED_SKETCH_MARKER);

    assert_eq!(
        extended_wide_construction_line_roster_indices(&payload, 0),
        Some([14, 15])
    );
    payload[66..68].copy_from_slice(&14u16.to_le_bytes());
    assert_eq!(
        extended_wide_construction_line_roster_indices(&payload, 0),
        None
    );
    payload[66..68].copy_from_slice(&15u16.to_le_bytes());
    payload[82] = 1;
    payload[84..88].fill(0);
    assert_eq!(
        extended_wide_construction_line_roster_indices(&payload, 0),
        Some([14, 15])
    );
    payload[82] = 2;
    assert_eq!(
        extended_wide_construction_line_roster_indices(&payload, 0),
        None
    );
    payload[82] = 0;
    assert_eq!(
        extended_wide_construction_line_roster_indices(&payload, 0),
        None
    );
}

#[test]
fn extended_geometry_locus_construction_line_uses_direct_point_object_ids() {
    let mut payload = vec![0; 96 + LEGACY_EXTENDED_SKETCH_MARKER.len()];
    payload[..LEGACY_EXTENDED_SKETCH_MARKER.len()].copy_from_slice(LEGACY_EXTENDED_SKETCH_MARKER);
    set_fields(
        &mut payload,
        "@5 ff ff ff ff 04 00 ff ff 00 00 80 bf u32:0 @23 05 00 01 00 02 00 @31 00 00 80 bf \
             00 00 0c 00 @48 f64:1.0 u16:13 u16:14 @64 f64:-1.0 @80 00 00 04 00 @88 u32:2 u32:3",
    );
    payload[96..].copy_from_slice(LEGACY_EXTENDED_SKETCH_MARKER);

    assert_eq!(
        extended_geometry_locus_construction_line_endpoint_indices(&payload, 0),
        Some([13, 14])
    );
    assert!(marker_is_selected_construction_line(&payload, 0));

    let entity = |id: &str, offset, object_index, kind, coordinates_m: Option<[f64; 2]>| {
        lane_marker(id, "feature", 0, offset, kind, coordinates_m)
            .with_test_identity(Some(object_index), None)
    };
    let curve = entity("curve", 0, 8, SketchInputKind::LineOrCircle, None);
    let first = entity("first", 100, 13, SketchInputKind::Point, Some([0.0, 0.0]));
    let second = entity("second", 200, 14, SketchInputKind::Point, Some([1.0, 0.0]));
    let markers = [&curve, &first, &second];
    assert_eq!(
        super::roster_curve_endpoint_markers(&payload, &curve, &markers)
            .into_iter()
            .map(crate::records::SketchInputEntity::id)
            .collect::<Vec<_>>(),
        ["first", "second"]
    );

    payload[58..60].copy_from_slice(&13u16.to_le_bytes());
    assert_eq!(
        extended_geometry_locus_construction_line_endpoint_indices(&payload, 0),
        None
    );
    assert!(!marker_is_selected_construction_line(&payload, 0));
}

#[test]
fn terminal_legacy_wide_curve_indexes_the_coordinate_roster() {
    let mut payload = marker_payload(LEGACY_SKETCH_MARKER, 128);
    set_fields(
        &mut payload,
        "@17 u32:1 @23 04 00 02 00 u16:1 @31 00 00 80 bf 00 00 04 00 @48 f64:1.0 @64 u16:12 \
             u16:13 u32:1 f64:-1.0",
    );

    assert_eq!(
        super::wide_indexed_curve_endpoint_indices(&payload, 0),
        Some([13, 14])
    );
    assert_eq!(
        super::coordinate_roster_endpoint_offset(&payload, 0),
        Some(64)
    );

    payload[127] = 1;
    assert_eq!(
        super::wide_indexed_curve_endpoint_indices(&payload, 0),
        None
    );
}

#[test]
fn terminal_legacy_profile_curve_addresses_consecutive_point_identities() {
    let mut wide = marker_payload(LEGACY_SKETCH_MARKER, 92 + LEGACY_SKETCH_MARKER.len());
    set_fields(
        &mut wide,
        "@23 04 00 02 00 u16:1 @31 00 00 80 bf 00 00 05 00 @48 f64:1.0 @64 u16:15 u16:16 @72 \
             f64:-1.0 00 00 02 00 u32:9 u32:12",
    );
    wide[92..].copy_from_slice(LEGACY_SKETCH_MARKER);

    assert_eq!(legacy_terminal_profile_endpoint_offset(&wide, 0), Some(64));
    assert_eq!(legacy_state_five_curve_endpoint_indices(&wide, 0), None);
    assert!(legacy_undetailed_profile_line(&wide, 0));
    let mut compact = wide;
    compact.copy_within(64..84, 56);
    compact.truncate(84 + LEGACY_SKETCH_MARKER.len());
    compact[76..80].copy_from_slice(&9u32.to_le_bytes());
    compact[80..84].copy_from_slice(&12u32.to_le_bytes());
    compact[84..].copy_from_slice(LEGACY_SKETCH_MARKER);
    assert_eq!(
        legacy_terminal_profile_endpoint_offset(&compact, 0),
        Some(56)
    );
    assert_eq!(legacy_state_five_curve_endpoint_indices(&compact, 0), None);
    assert!(legacy_undetailed_profile_line(&compact, 0));

    compact[72..76].fill(0);
    assert_eq!(legacy_terminal_profile_endpoint_offset(&compact, 0), None);
}

#[test]
fn unlocated_legacy_geometry_handle_has_no_neutral_geometry() {
    let mut payload = marker_payload(LEGACY_SKETCH_MARKER, 142 + LEGACY_SKETCH_MARKER.len());
    set_fields(
        &mut payload,
        "@23 05 00 01 00 u16:1 @31 00 00 80 bf 00 00 05 00 @48 f64:1.0 @64 12 00 @92 fe ff ff \
             ff",
    );
    payload[142..].copy_from_slice(LEGACY_SKETCH_MARKER);

    assert!(legacy_unlocated_geometry_handle(&payload, 0));
    payload[92] = 0;
    assert!(!legacy_unlocated_geometry_handle(&payload, 0));
}

#[test]
fn compact_legacy_profile_selected_axis_indexes_the_coordinate_roster() {
    let mut payload = marker_payload(LEGACY_SKETCH_MARKER, 92 + LEGACY_SKETCH_MARKER.len());
    set_fields(
        &mut payload,
        "@17 u32:2 @23 04 00 02 00 02 00 @31 00 00 80 bf 00 00 0c 00 @48 f64:1.0 @64 u16:7 \
             u16:8 @72 f64:-1.0 00 00 01 00",
    );
    payload[92..].copy_from_slice(LEGACY_SKETCH_MARKER);

    assert_eq!(
        super::legacy_profile_roster_selected_axis_endpoint_indices(&payload, 0),
        Some([8, 9])
    );
    assert!(marker_is_selected_construction_line(&payload, 0));
    payload[80..84].copy_from_slice(&[0x00, 0x00, 0x02, 0x00]);
    assert_eq!(
        super::legacy_profile_roster_selected_axis_endpoint_indices(&payload, 0),
        Some([8, 9])
    );
    assert!(marker_is_selected_construction_line(&payload, 0));
    payload[80..84].fill(0);
    assert_eq!(
        super::legacy_profile_roster_selected_axis_endpoint_indices(&payload, 0),
        None
    );
    payload[84..88].copy_from_slice(&1u32.to_le_bytes());
    payload[88..92].copy_from_slice(&1u32.to_le_bytes());
    assert_eq!(
        super::legacy_profile_roster_selected_axis_endpoint_indices(&payload, 0),
        Some([8, 9])
    );
    assert!(marker_is_selected_construction_line(&payload, 0));
    payload[88..92].copy_from_slice(&2u32.to_le_bytes());
    assert_eq!(
        super::legacy_profile_roster_selected_axis_endpoint_indices(&payload, 0),
        None
    );

    payload[17..21].copy_from_slice(&1u32.to_le_bytes());
    payload[80..84].fill(0);
    payload[84..88].fill(0);
    payload[88..92].copy_from_slice(&29u32.to_le_bytes());
    assert_eq!(
        super::legacy_profile_roster_selected_axis_endpoint_indices(&payload, 0),
        Some([8, 9])
    );
    assert!(marker_is_selected_construction_line(&payload, 0));
    payload[88..92].fill(0);
    assert_eq!(
        super::legacy_profile_roster_selected_axis_endpoint_indices(&payload, 0),
        None
    );
}

#[test]
fn standard_legacy_compact_selected_axis_indexes_the_coordinate_roster() {
    let mut payload = marker_payload(LEGACY_SKETCH_MARKER, 84 + LEGACY_SKETCH_MARKER.len());
    set_fields(
        &mut payload,
        "@17 u32:2 @23 04 00 02 00 u16:2 @31 00 00 80 bf 00 00 0c 00 @48 f64:1.0 u16:7 u16:8 \
             @64 f64:-1.0 @74 u16:2",
    );
    payload[84..].copy_from_slice(LEGACY_SKETCH_MARKER);

    assert_eq!(
        super::standard_legacy_compact_selected_axis_endpoint_indices(&payload, 0),
        Some([8, 9])
    );
    assert!(marker_is_selected_construction_line(&payload, 0));
}

#[test]
fn compact_legacy_selected_axis_distinguishes_direct_and_roster_ids() {
    let mut payload = marker_payload(LEGACY_SKETCH_MARKER, 84 + LEGACY_SKETCH_MARKER.len());
    set_fields(
        &mut payload,
        "@17 u32:2 @23 04 00 02 00 02 00 @31 00 00 80 bf 00 00 0c 00 @48 f64:1.0 u16:2 u16:3 \
             @64 f64:-1.0 @74 01 @80 u32:2",
    );
    payload[84..].copy_from_slice(LEGACY_SKETCH_MARKER);

    assert_eq!(
        legacy_direct_compact_selected_axis_endpoint_indices(&payload, 0),
        Some([2, 3])
    );
    payload[72..76].fill(0);
    payload[76..80].copy_from_slice(&1u32.to_le_bytes());
    payload[80..84].copy_from_slice(&1u32.to_le_bytes());
    assert_eq!(
        legacy_direct_compact_selected_axis_endpoint_indices(&payload, 0),
        None
    );
    assert_eq!(
        super::legacy_compact_roster_selected_axis_endpoint_indices(&payload, 0),
        Some([3, 4])
    );
    assert_eq!(coordinate_roster_endpoint_offset(&payload, 0), Some(56));
    assert!(marker_is_selected_construction_line(&payload, 0));
    payload[80..84].copy_from_slice(&2u32.to_le_bytes());
    assert_eq!(
        super::legacy_compact_roster_selected_axis_endpoint_indices(&payload, 0),
        None
    );
    payload[80..84].copy_from_slice(&1u32.to_le_bytes());
    payload[58..60].copy_from_slice(&2u16.to_le_bytes());
    assert_eq!(
        super::legacy_compact_roster_selected_axis_endpoint_indices(&payload, 0),
        None
    );
}

#[test]
fn legacy_code_six_axis_excludes_role_two_code_three_chords() {
    let mut payload = marker_payload(LEGACY_SKETCH_MARKER, 92 + LEGACY_SKETCH_MARKER.len());
    set_fields(
        &mut payload,
        "@17 u32:6 @23 04 00 02 00 02 00 @31 00 00 80 bf 00 00 0c 00 @48 f64:1.0 @64 u16:7 \
             u16:8 @72 f64:-1.0 00 00 02 00 @88 u32:2",
    );
    payload[92..].copy_from_slice(LEGACY_SKETCH_MARKER);

    assert_eq!(
        super::legacy_code_five_or_six_selected_axis_endpoint_indices(&payload, 0),
        Some([8, 9])
    );
    assert!(marker_is_selected_construction_line(&payload, 0));
    payload[17..21].copy_from_slice(&3u32.to_le_bytes());
    assert_eq!(
        super::legacy_code_five_or_six_selected_axis_endpoint_indices(&payload, 0),
        None
    );
    assert!(!marker_is_selected_construction_line(&payload, 0));
}

#[test]
fn legacy_code_five_axis_requires_distinct_trailing_identities() {
    let mut payload = marker_payload(LEGACY_SKETCH_MARKER, 92 + LEGACY_SKETCH_MARKER.len());
    set_fields(
        &mut payload,
        "@17 u32:5 @23 04 00 02 00 02 00 @31 00 00 80 bf 00 00 0c 00 @48 f64:1.0 @64 u16:7 \
             u16:8 @72 f64:-1.0 @84 u32:1 u32:3",
    );
    payload[92..].copy_from_slice(LEGACY_SKETCH_MARKER);

    assert_eq!(
        super::legacy_code_five_or_six_selected_axis_endpoint_indices(&payload, 0),
        Some([8, 9])
    );
    assert!(marker_is_selected_construction_line(&payload, 0));
    payload[88..92].copy_from_slice(&1u32.to_le_bytes());
    assert_eq!(
        super::legacy_code_five_or_six_selected_axis_endpoint_indices(&payload, 0),
        None
    );
    assert!(!marker_is_selected_construction_line(&payload, 0));
}

#[test]
fn compact_legacy_state_five_line_indexes_the_coordinate_roster() {
    let mut payload = marker_payload(LEGACY_SKETCH_MARKER, 92 + LEGACY_SKETCH_MARKER.len());
    set_fields(
        &mut payload,
        "@23 04 00 02 00 u16:1 @31 00 00 80 bf 00 00 05 00 @48 f64:1.0 @64 u16:6 u16:9 @72 \
             f64:-1.0",
    );
    payload[92..].copy_from_slice(LEGACY_SKETCH_MARKER);

    assert_eq!(
        legacy_state_five_curve_endpoint_indices(&payload, 0),
        Some([7, 10])
    );
    assert!(legacy_undetailed_profile_line(&payload, 0));
    payload[68..70].copy_from_slice(&1u16.to_le_bytes());
    assert_eq!(
        legacy_state_five_curve_endpoint_indices(&payload, 0),
        Some([7, 10])
    );
    payload[70..72].copy_from_slice(&1u16.to_le_bytes());
    assert_eq!(legacy_state_five_curve_endpoint_indices(&payload, 0), None);
    payload[68..72].fill(0);

    let mut compact = vec![0; 84 + LEGACY_SKETCH_MARKER.len()];
    compact[..56].copy_from_slice(&payload[..56]);
    set_fields(&mut compact, "@56 u16:6 u16:9 @64 f64:-1.0");
    compact[84..].copy_from_slice(LEGACY_SKETCH_MARKER);
    assert_eq!(
        legacy_state_five_curve_endpoint_indices(&compact, 0),
        Some([7, 10])
    );
    assert!(legacy_undetailed_profile_line(&compact, 0));
    compact[74..76].copy_from_slice(&1u16.to_le_bytes());
    assert_eq!(
        legacy_state_five_curve_endpoint_indices(&compact, 0),
        Some([7, 10])
    );
    compact[74..76].fill(0);
    compact[60..64].copy_from_slice(&1u32.to_le_bytes());
    assert_eq!(
        legacy_state_five_curve_endpoint_indices(&compact, 0),
        Some([7, 10])
    );
    compact[74..76].copy_from_slice(&2u16.to_le_bytes());
    assert_eq!(
        legacy_state_five_curve_endpoint_indices(&compact, 0),
        Some([7, 10])
    );
}

#[test]
fn legacy_geometry_locus_84_bounded_arc_without_detail_is_line() {
    let mut payload = marker_payload(LEGACY_SKETCH_MARKER, 84 + LEGACY_SKETCH_MARKER.len());
    payload[17..21].copy_from_slice(&2u32.to_le_bytes());
    payload[21..23].fill(0);
    payload[23..31].copy_from_slice(&[0x05, 0x00, 0x01, 0x00, 0x01, 0x00, 0x02, 0x00]);
    payload[31..39].copy_from_slice(&[0x00, 0x00, 0x80, 0xbf, 0x00, 0x00, 0x04, 0x00]);
    payload[39..48].fill(0);
    set_fields(&mut payload, "@48 f64:1.0 u16:0 u16:6 u32:1 f64:-1.0");
    payload[72..76].fill(0);
    payload[76..80].copy_from_slice(&4u32.to_le_bytes());
    payload[80..84].copy_from_slice(&3u32.to_le_bytes());
    payload[84..].copy_from_slice(LEGACY_SKETCH_MARKER);

    assert_eq!(
        compact_indexed_curve_endpoint_indices(&payload, 0),
        Some([1, 7])
    );
    assert!(legacy_undetailed_profile_line(&payload, 0));

    payload[29..31].copy_from_slice(&1u16.to_le_bytes());
    assert!(!legacy_undetailed_profile_line(&payload, 0));
    payload[29..31].copy_from_slice(&2u16.to_le_bytes());
    payload[80..84].copy_from_slice(&4u32.to_le_bytes());
    assert!(!legacy_undetailed_profile_line(&payload, 0));
}

#[test]
fn terminal_compact_indexed_curve_owns_its_endpoint_trailer() {
    let mut payload = marker_payload(LEGACY_SKETCH_MARKER, 102);
    set_fields(
        &mut payload,
        "@23 04 00 02 00 u16:1 @31 00 00 80 bf 00 00 04 00 @48 f64:1.0 u16:7 u16:9 u32:1 \
             f64:-1.0",
    );
    payload[72..76].copy_from_slice(&u32::MAX.to_le_bytes());
    payload[76..78].copy_from_slice(&8u16.to_le_bytes());
    for at in (78..94).step_by(4) {
        payload[at..at + 4].copy_from_slice(&(-2i32).to_le_bytes());
    }

    assert_eq!(
        compact_indexed_curve_endpoint_indices(&payload, 0),
        Some([8, 10])
    );

    payload[90] = 0;
    assert_eq!(compact_indexed_curve_endpoint_indices(&payload, 0), None);
}

#[test]
fn extended_compact_indexed_curves_own_their_endpoint_trailers() {
    let marker = |size: usize| {
        let mut payload = marker_payload(LEGACY_SKETCH_MARKER, size + LEGACY_SKETCH_MARKER.len());
        set_fields(
            &mut payload,
            "@23 04 00 02 00 u16:1 @31 00 00 80 bf 00 00 04 00 @48 f64:1.0 u16:4 u16:8 u32:1 \
                 f64:-1.0",
        );
        payload[size..].copy_from_slice(LEGACY_SKETCH_MARKER);
        payload
    };

    let mut compact_96 = marker(96);
    set_fields(&mut compact_96, "@82 u16:3 @88 u32:4 u32:1");
    assert_eq!(
        compact_indexed_curve_endpoint_indices(&compact_96, 0),
        Some([5, 9])
    );
    let valid_compact_96 = compact_96.clone();
    compact_96[84] = 1;
    assert_eq!(compact_indexed_curve_endpoint_indices(&compact_96, 0), None);

    let mut compact_104 = marker(104);
    compact_104[72..76].copy_from_slice(&(-1i32).to_le_bytes());
    compact_104[76..78].copy_from_slice(&5u16.to_le_bytes());
    for at in (78..94).step_by(4) {
        compact_104[at..at + 4].copy_from_slice(&(-2i32).to_le_bytes());
    }
    compact_104[96..100].copy_from_slice(&6u32.to_le_bytes());
    compact_104[100..104].copy_from_slice(&2u32.to_le_bytes());
    assert_eq!(
        compact_indexed_curve_endpoint_indices(&compact_104, 0),
        Some([5, 9])
    );
    let valid_compact_104 = compact_104.clone();
    compact_104[94] = 1;
    assert_eq!(
        compact_indexed_curve_endpoint_indices(&compact_104, 0),
        None
    );
    let mut current_compact_104 = valid_compact_104.clone();
    current_compact_104[..SKETCH_MARKER.len()].copy_from_slice(SKETCH_MARKER);
    current_compact_104[17..21].copy_from_slice(&2u32.to_le_bytes());
    current_compact_104[104..].copy_from_slice(SKETCH_MARKER);
    assert!(current_undetailed_bounded_curve_is_line(
        &current_compact_104,
        0
    ));
    current_compact_104[58..60].copy_from_slice(&4u16.to_le_bytes());
    assert!(!current_undetailed_bounded_curve_is_line(
        &current_compact_104,
        0
    ));

    let extended = |mut payload: Vec<u8>| {
        payload[..LEGACY_EXTENDED_SKETCH_MARKER.len()]
            .copy_from_slice(LEGACY_EXTENDED_SKETCH_MARKER);
        let size = payload.len() - LEGACY_SKETCH_MARKER.len();
        payload[size..size + LEGACY_EXTENDED_SKETCH_MARKER.len()]
            .copy_from_slice(LEGACY_EXTENDED_SKETCH_MARKER);
        payload
    };
    let mut extended_code_one_104 = extended(valid_compact_104.clone());
    extended_code_one_104[17..21].copy_from_slice(&1u32.to_le_bytes());
    assert_eq!(
        super::extended_compact_indexed_curve_endpoint_indices(&extended_code_one_104, 0),
        Some([5, 9])
    );
    let entity = |id: &str, offset, object_index, coordinates_m: Option<[f64; 2]>, kind| {
        lane_marker(id, "profile", 0, offset, kind, coordinates_m)
            .with_test_identity(object_index, None)
    };
    let curve = entity("curve", 0, None, None, SketchInputKind::LineOrCircle);
    let start = entity(
        "start",
        1,
        Some(5),
        Some([0.0, 0.0]),
        SketchInputKind::Point,
    );
    let end = entity("end", 2, Some(9), Some([1.0, 0.0]), SketchInputKind::Point);
    let markers = [&curve, &start, &end];
    assert_eq!(
        roster_curve_endpoint_markers(&extended_code_one_104, &curve, &markers)
            .into_iter()
            .map(crate::records::SketchInputEntity::id)
            .collect::<Vec<_>>(),
        vec!["start", "end"]
    );
    let normalized_payload = extended(valid_compact_96);
    assert_eq!(
        super::extended_compact_indexed_curve_endpoint_indices(&normalized_payload, 0),
        Some([5, 9])
    );
    assert!(current_undetailed_bounded_curve_is_line(
        &normalized_payload,
        0
    ));
    let entity = |id: &str, offset, object_index, coordinates_m: Option<[f64; 2]>| {
        lane_marker(
            id,
            "profile",
            0,
            offset,
            SketchInputKind::LineOrCircle,
            coordinates_m,
        )
        .with_test_identity(object_index, None)
    };
    let mut lane = FeatureInputLane {
        native_payload: normalized_payload.into(),
        sketch_entities: vec![
            entity("curve", 0, None, None),
            entity("start", 1, Some(5), Some([0.0, 0.0])),
            entity("end", 2, Some(9), Some([1.0, 0.0])),
        ],
        ..bare_lane("lane")
    };
    normalize_indexed_curve_entities(&mut lane);
    assert_eq!(lane.sketch_entities[1].kind(), SketchInputKind::Point);
    assert_eq!(lane.sketch_entities[2].kind(), SketchInputKind::Point);
    assert_eq!(
        super::extended_compact_indexed_curve_endpoint_indices(&extended(valid_compact_104), 0,),
        None
    );

    let mut continuation_120 = vec![0; 140];
    continuation_120[..80].copy_from_slice(&marker(84)[..80]);
    continuation_120[..LEGACY_EXTENDED_SKETCH_MARKER.len()]
        .copy_from_slice(LEGACY_EXTENDED_SKETCH_MARKER);
    continuation_120[120..122].copy_from_slice(&32u16.to_le_bytes());
    continuation_120[122..126].copy_from_slice(CLASS_MARKER);
    continuation_120[126..128].copy_from_slice(&12u16.to_le_bytes());
    continuation_120[128..].copy_from_slice(b"sgPntPntDist");
    assert_eq!(
        super::extended_compact_indexed_curve_endpoint_indices(&continuation_120, 0),
        Some([5, 9])
    );
    set_fields(
        &mut continuation_120,
        "@122 f7 81 00 00 00 00 e6 81 1c 81 ff fe ff 02 44 00 31 00",
    );
    assert_eq!(
        super::extended_compact_indexed_curve_endpoint_indices(&continuation_120, 0),
        Some([5, 9])
    );
    continuation_120[130..132].copy_from_slice(&[0xe6, 0x81]);
    assert_eq!(
        super::extended_compact_indexed_curve_endpoint_indices(&continuation_120, 0),
        None
    );
    continuation_120[130..132].copy_from_slice(&[0x1c, 0x81]);
    continuation_120[119] = 1;
    assert_eq!(
        super::extended_compact_indexed_curve_endpoint_indices(&continuation_120, 0),
        None
    );

    let mut reference_table_126 = vec![0; 206];
    reference_table_126[..80].copy_from_slice(&marker(84)[..80]);
    reference_table_126[..SKETCH_MARKER.len()].copy_from_slice(SKETCH_MARKER);
    reference_table_126[126..128].copy_from_slice(&12u16.to_le_bytes());
    reference_table_126[136..140].fill(0xff);
    set_fields(
        &mut reference_table_126,
        "@154 u32:5 u32:2 @166 fe ff 00 00 u16:0x88c5",
    );
    reference_table_126[174..178].fill(0xff);
    reference_table_126[190..194].fill(0xff);
    assert_eq!(
        compact_indexed_curve_endpoint_indices(&reference_table_126, 0),
        Some([5, 9])
    );
    reference_table_126[126..128].fill(0);
    assert_eq!(
        compact_indexed_curve_endpoint_indices(&reference_table_126, 0),
        None
    );
}

#[test]
fn legacy_compact_96_profile_line_falls_back_to_one_based_complete_roster() {
    let mut payload = marker_payload(LEGACY_SKETCH_MARKER, 96 + LEGACY_SKETCH_MARKER.len());
    set_fields(
        &mut payload,
        "@17 u32:1 @23 04 00 02 00 u16:1 u16:1 00 00 80 bf 00 00 04 00 @48 f64:1.0 u16:15 \
             u16:3 u32:1 f64:-1.0 @82 u16:1 @88 u32:6 u32:1",
    );
    payload[96..].copy_from_slice(LEGACY_SKETCH_MARKER);

    let entity = |id: String, offset, kind, coordinates_m: Option<[f64; 2]>| {
        lane_marker(&id, "feature", 0, offset, kind, coordinates_m)
    };
    let mut entities = vec![entity(
        "curve".into(),
        0,
        SketchInputKind::LineOrCircle,
        None,
    )];
    entities.extend((1..=15).map(|index| {
        entity(
            format!("point-{index}"),
            index,
            SketchInputKind::Point,
            Some([f64::from(u32::try_from(index).unwrap()), 0.0]),
        )
    }));
    let markers = entities.iter().collect::<Vec<_>>();

    assert_eq!(
        roster_curve_endpoint_markers(&payload, &entities[0], &markers)
            .into_iter()
            .map(crate::records::SketchInputEntity::id)
            .collect::<Vec<_>>(),
        vec!["point-14", "point-2"]
    );
}

#[test]
fn wide_indexed_curve_owns_its_endpoint_trailer_in_all_generations() {
    let detail = 92;
    let mut payload = marker_payload(LEGACY_EXTENDED_SKETCH_MARKER, detail + 80);
    set_fields(
        &mut payload,
        "@17 u32:2 @23 05 00 01 00 u16:1 @31 00 00 80 bf 00 00 04 00 @48 f64:1.0 @64 u16:6 \
             u16:10 01 00 00 00 f64:-1.0",
    );
    payload[detail..detail + LEGACY_EXTENDED_SKETCH_MARKER.len()]
        .copy_from_slice(LEGACY_EXTENDED_SKETCH_MARKER);
    set_fields(
        &mut payload[detail..],
        "@5 ff ff ff ff 04 00 ff ff 00 00 80 bf @23 05 00 01 00 u16:2 @31 00 00 80 bf 00 00 \
             0c 00 @48 f64:1.0 @64 f64:-1.0",
    );

    assert_eq!(
        wide_indexed_curve_endpoint_indices(&payload, 0),
        Some([7, 11])
    );
    assert_eq!(marker_local_links(&payload, 0), None);
    assert!(!marker_is_selected_construction_line(&payload, 0));
    assert_eq!(
        compact_bounded_curve_tangent(&payload, 0),
        Some([-1.0, 0.0])
    );

    payload[23..27].copy_from_slice(&[0x04, 0x00, 0x02, 0x00]);
    payload[detail + 23..detail + 27].copy_from_slice(&[0x04, 0x00, 0x02, 0x00]);
    assert_eq!(
        wide_indexed_curve_endpoint_indices(&payload, 0),
        Some([7, 11])
    );

    let entity = |id: &str,
                  offset: u64,
                  object_index: Option<u32>,
                  coordinates_m: Option<[f64; 2]>,
                  kind: SketchInputKind| {
        lane_marker(id, "profile", 0, offset, kind, coordinates_m)
            .with_test_identity(object_index, None)
    };
    let mut lane = FeatureInputLane {
        native_payload: payload.clone().into(),
        sketch_entities: vec![
            entity("curve", 0, None, None, SketchInputKind::Arc),
            entity(
                "start",
                1,
                Some(7),
                Some([0.0, 0.0]),
                SketchInputKind::LineOrCircle,
            ),
            entity(
                "end",
                2,
                Some(11),
                Some([1.0, 0.0]),
                SketchInputKind::LineOrCircle,
            ),
        ],
        ..bare_lane("lane")
    };
    normalize_indexed_curve_entities(&mut lane);
    assert_eq!(lane.sketch_entities[1].kind(), SketchInputKind::Point);
    assert_eq!(lane.sketch_entities[2].kind(), SketchInputKind::Point);

    payload[..LEGACY_SKETCH_MARKER.len()].copy_from_slice(LEGACY_SKETCH_MARKER);
    assert_eq!(
        wide_indexed_curve_endpoint_indices(&payload, 0),
        Some([7, 11])
    );
    payload[35..39].copy_from_slice(&[0x00, 0x00, 0x44, 0x00]);
    assert_eq!(
        wide_indexed_curve_endpoint_indices(&payload, 0),
        Some([7, 11])
    );
    payload[35..39].copy_from_slice(&[0x00, 0x00, 0x84, 0x00]);
    assert_eq!(
        wide_indexed_curve_endpoint_indices(&payload, 0),
        Some([7, 11])
    );
    payload[35..39].copy_from_slice(&[0x00, 0x00, 0x04, 0x00]);

    payload[..LEGACY_EXTENDED_SKETCH_MARKER.len()].copy_from_slice(LEGACY_EXTENDED_SKETCH_MARKER);
    payload[23..27].copy_from_slice(&[0x04, 0x00, 0x02, 0x00]);
    payload[detail + 23..detail + 27].copy_from_slice(&[0x04, 0x00, 0x02, 0x00]);
    assert_eq!(
        wide_indexed_curve_endpoint_indices(&payload, 0),
        Some([7, 11])
    );
    assert!(!marker_is_selected_construction_line(&payload, 0));
    assert_eq!(
        compact_bounded_curve_tangent(&payload, 0),
        Some([-1.0, 0.0])
    );

    payload[..SKETCH_MARKER.len()].copy_from_slice(SKETCH_MARKER);
    payload[23..27].copy_from_slice(&[0x05, 0x00, 0x01, 0x00]);
    payload[detail + 23..detail + 27].copy_from_slice(&[0x05, 0x00, 0x01, 0x00]);
    assert_eq!(
        wide_indexed_curve_endpoint_indices(&payload, 0),
        Some([7, 11])
    );
    assert_eq!(marker_local_links(&payload, 0), None);
    assert_eq!(
        compact_bounded_curve_tangent(&payload, 0),
        Some([-1.0, 0.0])
    );
    assert_eq!(
        sketch_input_entities(&payload, "lane")[0].kind(),
        SketchInputKind::LineOrCircle
    );

    payload[23..27].copy_from_slice(&[0x04, 0x00, 0x02, 0x00]);
    assert_eq!(
        sketch_input_entities(&payload, "lane")[0].kind(),
        SketchInputKind::Arc
    );

    let mut coordinate_line = vec![0; 134 + SKETCH_MARKER.len()];
    coordinate_line[..SKETCH_MARKER.len()].copy_from_slice(SKETCH_MARKER);
    coordinate_line[5..13].fill(0xff);
    set_fields(
        &mut coordinate_line,
        "@13 00 00 80 bf u32:2 @23 05 00 01 00 u16:1 @48 f64:1.0 @64 1e 00 f64:0.015 f64:0.0",
    );
    coordinate_line[134..].copy_from_slice(SKETCH_MARKER);
    assert_eq!(
        sketch_input_entities(&coordinate_line, "lane")[0].kind(),
        SketchInputKind::LineOrCircle
    );

    let mut legacy_112 = vec![0; 112 + LEGACY_SKETCH_MARKER.len()];
    legacy_112[..80].copy_from_slice(&payload[..80]);
    legacy_112[..LEGACY_SKETCH_MARKER.len()].copy_from_slice(LEGACY_SKETCH_MARKER);
    legacy_112[80..84].copy_from_slice(&1i32.to_le_bytes());
    legacy_112[84..86].copy_from_slice(&4u16.to_le_bytes());
    for offset in (86..102).step_by(4) {
        legacy_112[offset..offset + 4].copy_from_slice(&(-2i32).to_le_bytes());
    }
    legacy_112[104..108].copy_from_slice(&583u32.to_le_bytes());
    legacy_112[108..112].copy_from_slice(&450u32.to_le_bytes());
    legacy_112[112..].copy_from_slice(LEGACY_SKETCH_MARKER);
    assert_eq!(
        wide_indexed_curve_endpoint_indices(&legacy_112, 0),
        Some([7, 11])
    );
    legacy_112[98] = 0;
    assert_eq!(wide_indexed_curve_endpoint_indices(&legacy_112, 0), None);

    let mut current_112 = legacy_112;
    current_112[..SKETCH_MARKER.len()].copy_from_slice(SKETCH_MARKER);
    set_fields(
        &mut current_112,
        "@23 05 00 01 00 @29 u16:1 @35 00 00 44 00 @80 i32:-1 @98 i32:-2",
    );
    current_112[112..112 + SKETCH_MARKER.len()].copy_from_slice(SKETCH_MARKER);
    assert_eq!(
        wide_indexed_curve_endpoint_indices(&current_112, 0),
        Some([7, 11])
    );
    let mut current_112_with_detail = current_112.clone();
    current_112_with_detail.resize(112 + 80, 0);
    current_112_with_detail[112..112 + 80].copy_from_slice(&payload[detail..detail + 80]);
    assert_eq!(
        compact_bounded_curve_tangent(&current_112_with_detail, 0),
        Some([-1.0, 0.0])
    );
    current_112_with_detail[84..86].copy_from_slice(&3u16.to_le_bytes());
    assert_eq!(
        compact_bounded_curve_tangent(&current_112_with_detail, 0),
        None
    );
    current_112[17..21].copy_from_slice(&1u32.to_le_bytes());
    assert_eq!(wide_indexed_curve_endpoint_indices(&current_112, 0), None);
    current_112[17..21].copy_from_slice(&2u32.to_le_bytes());
    current_112[84..86].copy_from_slice(&3u16.to_le_bytes());
    assert_eq!(wide_indexed_curve_endpoint_indices(&current_112, 0), None);

    let mut legacy_terminal = vec![0; 156];
    legacy_terminal[..80].copy_from_slice(&payload[..80]);
    legacy_terminal[..LEGACY_SKETCH_MARKER.len()].copy_from_slice(LEGACY_SKETCH_MARKER);
    set_fields(&mut legacy_terminal, "@17 u32:1 @80 i32:1 u16:12");
    for offset in (86..102).step_by(4) {
        legacy_terminal[offset..offset + 4].copy_from_slice(&(-2i32).to_le_bytes());
    }
    legacy_terminal[136..138].copy_from_slice(&[0x05, 0x00]);
    legacy_terminal[138..142].copy_from_slice(CLASS_MARKER);
    legacy_terminal[142..144].copy_from_slice(&12u16.to_le_bytes());
    legacy_terminal[144..].copy_from_slice(b"sgPntPntDist");
    assert_eq!(
        wide_indexed_curve_endpoint_indices(&legacy_terminal, 0),
        Some([7, 11])
    );
    assert_eq!(
        coordinate_roster_endpoint_offset(&legacy_terminal, 0),
        Some(64)
    );
    legacy_terminal[135] = 1;
    assert_eq!(
        wide_indexed_curve_endpoint_indices(&legacy_terminal, 0),
        None
    );
}

#[test]
fn current_wide_arc_uses_direct_point_ids_with_an_arc_center_carrier() {
    let mut payload = marker_payload(SKETCH_MARKER, 92 + SKETCH_MARKER.len());
    set_fields(
        &mut payload,
        "@17 u32:2 @23 04 00 02 00 01 00 @31 00 00 80 bf 00 00 04 00 @48 f64:1.0 @64 u16:6 \
             u16:5 u32:1 f64:-1.0 @84 u32:4 u32:3",
    );
    payload[92..].copy_from_slice(SKETCH_MARKER);
    let entity =
        |id: &str, object_index, coordinates_m: Option<[f64; 2]>, kind: SketchInputKind| {
            lane_marker(id, "sketch", 0, 0, kind, coordinates_m)
                .with_test_identity(object_index, None)
        };
    let entities = [
        entity("curve", Some(2), None, SketchInputKind::Arc),
        entity("center", Some(4), Some([0.0, 0.0]), SketchInputKind::Arc),
        entity("start", Some(6), Some([0.0, 1.0]), SketchInputKind::Point),
        entity("end", Some(5), Some([0.0, -1.0]), SketchInputKind::Point),
        entity("shifted", Some(7), Some([2.0, 0.0]), SketchInputKind::Point),
    ];
    let markers = entities.iter().collect::<Vec<_>>();

    let crate::resolved_features::endpoints::CurrentWideArc(endpoints, center) =
        current_wide_arc_direct_markers(&payload, &entities[0], &markers)
            .expect("direct endpoint IDs");
    assert_eq!(
        endpoints
            .iter()
            .map(|endpoint| endpoint.id())
            .collect::<Vec<_>>(),
        ["start", "end"]
    );
    assert_eq!(
        coordinate_roster_arc_center(
            &payload,
            &entities[0],
            &markers,
            [endpoints[0], endpoints[1]]
        ),
        Some(center)
    );
    let unrelated = (100u32..103)
        .map(|index| {
            let mut marker = entity(
                "unrelated",
                Some(index),
                Some([2.0, 0.0]),
                SketchInputKind::Point,
            );
            marker.feature_ref = Some("unrelated-owner".repeat(64));
            marker
        })
        .collect::<Vec<_>>();
    let expanded = markers
        .iter()
        .copied()
        .chain(unrelated.iter())
        .collect::<Vec<_>>();
    let crate::resolved_features::endpoints::CurrentWideArc(endpoints, center) =
        current_wide_arc_direct_markers(&payload, &entities[0], &expanded).unwrap();
    assert_eq!(endpoints.map(SketchInputEntity::id), ["start", "end"]);
    assert_eq!(center, [0.0, 0.0]);
}

#[test]
fn wide_line_uses_direct_point_ids_after_one_based_resolution_fails() {
    let mut payload = marker_payload(SKETCH_MARKER, 92 + SKETCH_MARKER.len());
    set_fields(
        &mut payload,
        "@17 u32:1 @23 04 00 02 00 01 00 01 00 00 00 80 bf 00 00 04 00 @48 f64:1.0 @64 u16:7 \
             u16:8 u32:1 f64:-1.0",
    );
    payload[92..].copy_from_slice(SKETCH_MARKER);
    let entity =
        |id: &str, object_index, coordinates_m: Option<[f64; 2]>, kind: SketchInputKind| {
            lane_marker(id, "sketch", 0, 0, kind, coordinates_m)
                .with_test_identity(object_index, None)
        };
    let entities = [
        entity("curve", Some(6), None, SketchInputKind::LineOrCircle),
        entity("start", Some(7), Some([-1.0, 0.0]), SketchInputKind::Point),
        entity("end", Some(8), Some([1.0, 0.0]), SketchInputKind::Point),
    ];
    let markers = entities.iter().collect::<Vec<_>>();

    let endpoints = wide_direct_line_endpoint_markers(&payload, &entities[0], &markers)
        .expect("direct point IDs");
    assert_eq!(
        endpoints
            .iter()
            .map(|endpoint| endpoint.id())
            .collect::<Vec<_>>(),
        ["start", "end"]
    );

    payload[..LEGACY_EXTENDED_SKETCH_MARKER.len()].copy_from_slice(LEGACY_EXTENDED_SKETCH_MARKER);
    payload[64..66].fill(0);
    let zero = entity("zero", None, Some([0.0, 0.0]), SketchInputKind::Point);
    let extended = [&entities[0], &zero, &entities[2]];
    let endpoints = wide_direct_line_endpoint_markers(&payload, &entities[0], &extended)
        .expect("unique zero-identity point");
    assert_eq!(endpoints[0].id(), "zero");

    let other_zero = entity("other-zero", None, Some([2.0, 0.0]), SketchInputKind::Point);
    let ambiguous = [&entities[0], &zero, &other_zero, &entities[2]];
    assert_eq!(
        wide_direct_line_endpoint_markers(&payload, &entities[0], &ambiguous),
        None
    );
    payload[92] = 0;
    assert_eq!(
        wide_direct_line_endpoint_markers(&payload, &entities[0], &extended),
        None
    );
}

#[test]
fn extended_marker104_arc_prefers_point_roster_endpoints() {
    let mut payload = marker_payload(
        LEGACY_EXTENDED_SKETCH_MARKER,
        104 + LEGACY_EXTENDED_SKETCH_MARKER.len(),
    );
    set_fields(
        &mut payload,
        "@17 u32:0 @23 04 00 02 00 01 00 01 00 00 00 80 bf 00 00 04 00 @48 f64:1.0 u16:4 \
             u16:6 u32:1 f64:-1.0 i32:1",
    );
    for start in (78..94).step_by(4) {
        payload[start..start + 4].copy_from_slice(&(-2i32).to_le_bytes());
    }
    payload[96..100].copy_from_slice(&2u32.to_le_bytes());
    payload[100..104].copy_from_slice(&2u32.to_le_bytes());
    payload[104..].copy_from_slice(LEGACY_EXTENDED_SKETCH_MARKER);
    let entity = |id: &str, offset, object_index, coordinates_m: Option<[f64; 2]>, kind| {
        lane_marker(id, "sketch", 0, offset, kind, coordinates_m)
            .with_test_identity(object_index, None)
    };
    let curve = entity("curve", 0, None, None, SketchInputKind::Arc);
    let object_indices = [1, 2, 4, 5, 6, 7, 8];
    let points = object_indices.map(|object_index| {
        entity(
            &format!("point-{object_index}"),
            u64::from(object_index) * 10,
            Some(object_index),
            Some([f64::from(object_index), 0.0]),
            SketchInputKind::Point,
        )
    });
    let markers = std::iter::once(&curve)
        .chain(points.iter())
        .collect::<Vec<_>>();

    assert!(indexed_arc_uses_coordinate_center(&payload, 0));
    assert_eq!(coordinate_roster_endpoint_offset(&payload, 0), Some(56));
    let endpoints = roster_curve_endpoint_markers(&payload, &curve, &markers);
    assert_eq!(
        endpoints
            .iter()
            .map(|endpoint| endpoint.id())
            .collect::<Vec<_>>(),
        ["point-6", "point-8"]
    );
}

#[test]
fn extended_geometry_104_arc_uses_zero_based_roster_and_center_index() {
    let mut payload = marker_payload(
        LEGACY_EXTENDED_SKETCH_MARKER,
        104 + LEGACY_EXTENDED_SKETCH_MARKER.len(),
    );
    set_fields(
        &mut payload,
        "@17 u32:0 @23 05 00 01 00 01 00 01 00 00 00 80 bf 00 00 04 00 @48 f64:1.0 u16:1 \
             u16:2 u32:1 f64:-1.0 i32:1 u16:0",
    );
    for relative in (78..94).step_by(4) {
        payload[relative..relative + 4].copy_from_slice(&(-2i32).to_le_bytes());
    }
    payload[94..96].fill(0);
    payload[104..].copy_from_slice(LEGACY_EXTENDED_SKETCH_MARKER);

    let entity = |id: &str, offset, coordinates_m: Option<[f64; 2]>, kind| {
        lane_marker(id, "sketch", 0, offset, kind, coordinates_m)
    };
    let curve = entity("curve", 0, None, SketchInputKind::Arc);
    let center = entity("center", 10, Some([0.0, 0.0]), SketchInputKind::Point);
    let start = entity("start", 20, Some([1.0, 0.0]), SketchInputKind::Point);
    let end = entity("end", 30, Some([0.0, 1.0]), SketchInputKind::Point);
    let markers = [&curve, &center, &start, &end];

    assert!(indexed_arc_uses_coordinate_center(&payload, 0));
    assert_eq!(coordinate_roster_endpoint_offset(&payload, 0), Some(56));
    assert_eq!(
        roster_curve_endpoint_markers(&payload, &curve, &markers)
            .iter()
            .map(|marker| marker.id())
            .collect::<Vec<_>>(),
        ["start", "end"]
    );
    assert_eq!(
        coordinate_roster_arc_center(&payload, &curve, &markers, [&start, &end]),
        Some([0.0, 0.0])
    );

    payload[72..76].copy_from_slice(&(-1i32).to_le_bytes());
    assert!(indexed_arc_uses_coordinate_center(&payload, 0));
    assert_eq!(
        coordinate_roster_arc_center(&payload, &curve, &markers, [&start, &end]),
        Some([0.0, 0.0])
    );

    payload[76..78].copy_from_slice(&1u16.to_le_bytes());
    assert_eq!(
        coordinate_roster_arc_center(&payload, &curve, &markers, [&start, &end]),
        None
    );
}

#[test]
fn extended_compact_104_arc_uses_geometry_roster_for_center_index() {
    let mut payload = marker_payload(
        LEGACY_EXTENDED_SKETCH_MARKER,
        104 + LEGACY_EXTENDED_SKETCH_MARKER.len(),
    );
    set_fields(
        &mut payload,
        "@17 u32:0 @23 04 00 02 00 01 00 01 00 00 00 80 bf 00 00 04 00 @48 f64:1.0 u16:3 \
             u16:4 u32:1 f64:-1.0 i32:1",
    );
    for relative in (78..94).step_by(4) {
        payload[relative..relative + 4].copy_from_slice(&(-2i32).to_le_bytes());
    }
    payload[104..].copy_from_slice(LEGACY_EXTENDED_SKETCH_MARKER);

    let entity = |id: &str, offset, coordinates_m: Option<[f64; 2]>, kind| {
        lane_marker(id, "sketch", 0, offset, kind, coordinates_m)
    };
    let curve = entity("curve", 0, None, SketchInputKind::Arc);
    let relation = entity(
        "relation",
        1,
        Some([9.0, 9.0]),
        SketchInputKind::Relation(SketchRelationKind::Horizontal),
    );
    let first = entity("first", 10, Some([5.0, 5.0]), SketchInputKind::Point);
    let second = entity("second", 20, Some([6.0, 6.0]), SketchInputKind::Point);
    let center = entity("center", 30, Some([0.0, 0.0]), SketchInputKind::Point);
    let start = entity("start", 40, Some([1.0, 0.0]), SketchInputKind::Point);
    let end = entity("end", 50, Some([0.0, 1.0]), SketchInputKind::Point);
    let markers = [&curve, &relation, &first, &second, &center, &start, &end];

    assert!(indexed_arc_uses_coordinate_center(&payload, 0));
    assert_eq!(
        coordinate_roster_arc_center(&payload, &curve, &markers, [&start, &end]),
        Some([0.0, 0.0])
    );
}

#[test]
fn extended_terminal_102_profile_arc_uses_object_center_fallback() {
    let mut payload = marker_payload(LEGACY_EXTENDED_SKETCH_MARKER, 102);
    set_fields(
        &mut payload,
        "@17 u32:0 @23 04 00 02 00 01 00 01 00 00 00 80 bf 00 00 04 00 @48 f64:1.0 u16:7 \
             u16:5 u32:1 f64:-1.0 i32:1",
    );
    for relative in (78..94).step_by(4) {
        payload[relative..relative + 4].copy_from_slice(&(-2i32).to_le_bytes());
    }

    let entity = |id: &str, offset, object_index, coordinates_m: Option<[f64; 2]>, kind| {
        lane_marker(id, "sketch", 0, offset, kind, coordinates_m)
            .with_test_identity(object_index, None)
    };
    let curve = entity("curve", 0, None, None, SketchInputKind::Arc);
    let center = entity(
        "center",
        10,
        Some(4),
        Some([2.0, 0.0]),
        SketchInputKind::Point,
    );
    let start = entity(
        "start",
        20,
        Some(5),
        Some([0.0, 1.0]),
        SketchInputKind::Point,
    );
    let end = entity(
        "end",
        30,
        Some(7),
        Some([0.0, -1.0]),
        SketchInputKind::Point,
    );
    let markers = [&curve, &center, &start, &end];

    assert!(extended_profile_terminal_102_indexed_arc(&payload, 0));
    assert!(indexed_arc_uses_coordinate_center(&payload, 0));
    assert_eq!(coordinate_roster_endpoint_offset(&payload, 0), Some(56));
    assert_eq!(
        roster_curve_endpoint_markers(&payload, &curve, &markers)
            .iter()
            .map(|marker| marker.id())
            .collect::<Vec<_>>(),
        ["end", "start"]
    );
    assert_eq!(
        coordinate_roster_arc_center(&payload, &curve, &markers, [&end, &start]),
        Some([2.0, 0.0])
    );

    payload[94] = 1;
    assert!(!extended_profile_terminal_102_indexed_arc(&payload, 0));
    assert!(!indexed_arc_uses_coordinate_center(&payload, 0));
}

#[test]
fn coordinate_roster_arc_center_requires_matching_indexed_endpoints() {
    let mut payload = marker_payload(
        LEGACY_EXTENDED_SKETCH_MARKER,
        104 + LEGACY_EXTENDED_SKETCH_MARKER.len(),
    );
    set_fields(
        &mut payload,
        "@17 u32:0 @23 05 00 01 00 01 00 01 00 00 00 80 bf 00 00 04 00 @48 f64:1.0 u16:2 \
             u16:3 u32:1 f64:-1.0 i32:1 u16:3",
    );
    for relative in (78..94).step_by(4) {
        payload[relative..relative + 4].copy_from_slice(&(-2i32).to_le_bytes());
    }
    payload[104..].copy_from_slice(LEGACY_EXTENDED_SKETCH_MARKER);

    let entity = |id: &str, offset, kind, coordinates_m: Option<[f64; 2]>| {
        lane_marker(id, "feature", 0, offset, kind, coordinates_m)
    };
    let curve = entity("curve", 0, SketchInputKind::Arc, None);
    let relation = entity(
        "relation",
        1,
        SketchInputKind::Relation(SketchRelationKind::Horizontal),
        Some([9.0, 9.0]),
    );
    let start = entity("start", 10, SketchInputKind::Point, Some([1.0, 0.0]));
    let end = entity("end", 20, SketchInputKind::Point, Some([0.0, 1.0]));
    let center = entity("center", 30, SketchInputKind::Point, Some([0.0, 0.0]));
    let distractor = entity("distractor", 40, SketchInputKind::Point, Some([4.0, 4.0]));
    let markers = [&curve, &relation, &start, &end, &center, &distractor];

    assert_eq!(
        coordinate_roster_arc_center(&payload, &curve, &markers, [&start, &end]),
        None
    );
}

#[test]
fn extended_geometry_116_arc_uses_relation_tail_and_center_index() {
    let mut payload = marker_payload(
        LEGACY_EXTENDED_SKETCH_MARKER,
        116 + LEGACY_EXTENDED_SKETCH_MARKER.len(),
    );
    set_fields(
        &mut payload,
        "@17 u32:0 @23 05 00 01 00 01 00 01 00 00 00 80 bf 00 00 04 00 @48 f64:1.0 u16:1 \
             u16:3 u32:1 f64:-1.0 i32:-1 u16:2",
    );
    for relative in (78..94).step_by(4) {
        payload[relative..relative + 4].copy_from_slice(&(-2i32).to_le_bytes());
    }
    payload[94..102].fill(0);
    payload[102..106].copy_from_slice(&4u32.to_le_bytes());
    payload[106..112].fill(0);
    payload[112..116].copy_from_slice(&3u32.to_le_bytes());
    payload[116..].copy_from_slice(LEGACY_EXTENDED_SKETCH_MARKER);

    let entity = |id: &str, offset, coordinates_m: Option<[f64; 2]>, kind| {
        lane_marker(id, "sketch", 0, offset, kind, coordinates_m)
    };
    let curve = entity("curve", 0, None, SketchInputKind::Arc);
    let first = entity("first", 10, Some([9.0, 9.0]), SketchInputKind::Point);
    let start = entity("start", 20, Some([1.0, 0.0]), SketchInputKind::Point);
    let center = entity("center", 30, Some([0.0, 0.0]), SketchInputKind::Point);
    let end = entity("end", 40, Some([0.0, 1.0]), SketchInputKind::Point);
    let markers = [&curve, &first, &start, &center, &end];

    assert!(indexed_arc_uses_coordinate_center(&payload, 0));
    assert_eq!(coordinate_roster_endpoint_offset(&payload, 0), Some(56));
    assert_eq!(
        coordinate_roster_arc_center(&payload, &curve, &markers, [&start, &end]),
        Some([0.0, 0.0])
    );

    payload[58..60].copy_from_slice(&1u16.to_le_bytes());
    let (circle_center, radius) =
        equal_index_coordinate_roster_full_circle(&payload, &curve, &markers)
            .expect("116-byte equal-index circle");
    assert_eq!(circle_center, [9.0, 9.0]);
    assert!((radius - 145.0_f64.sqrt()).abs() < EPS_RADIUS);
}

#[test]
fn extended_geometry_terminal_circle_uses_dimension_tail() {
    let mut payload = marker_payload(LEGACY_EXTENDED_SKETCH_MARKER, 160);
    set_fields(
        &mut payload,
        "@17 u32:0 @23 05 00 01 00 01 00 01 00 00 00 80 bf 00 00 04 00 @48 f64:1.0 u16:2 \
             u16:2 u32:1 f64:-1.0 i32:1",
    );
    for relative in (78..94).step_by(4) {
        payload[relative..relative + 4].copy_from_slice(&(-2i32).to_le_bytes());
    }
    payload[94..128].fill(0);
    payload[128..130].copy_from_slice(&4u16.to_le_bytes());
    payload[130..134].copy_from_slice(&7u32.to_le_bytes());
    payload[134..136].fill(0);
    set_fields(&mut payload, "@136 u32:9 ff fe ff 02 44 00 31 00 f64:2.0");
    payload[156..160].fill(0xff);

    let entity = |id: &str, offset, coordinates_m: Option<[f64; 2]>, kind| {
        lane_marker(id, "sketch", 0, offset, kind, coordinates_m)
    };
    let circle = entity("circle", 0, None, SketchInputKind::Arc);
    let witness = entity("witness", 5, Some([9.0, 9.0]), SketchInputKind::Arc);
    let center = entity("center", 10, Some([0.0, 0.0]), SketchInputKind::Point);
    let radial = entity("radial", 20, Some([1.0, 0.0]), SketchInputKind::Point);
    let markers = [&circle, &witness, &center, &radial];

    assert_eq!(
        equal_index_coordinate_roster_full_circle(&payload, &circle, &markers),
        Some(([0.0, 0.0], 1.0))
    );
}

#[test]
fn legacy_compact_geometry_locus_code_two_is_a_profile_line() {
    let mut payload = marker_payload(LEGACY_SKETCH_MARKER, 84 + LEGACY_SKETCH_MARKER.len());
    set_fields(
        &mut payload,
        "@17 u32:2 @23 05 00 01 00 01 00 01 00 00 00 80 bf 00 00 04 00 @48 f64:1.0 u16:1 \
             u16:2 u32:1 f64:-1.0 @74 u16:2 u32:4 u32:3",
    );
    payload[84..].copy_from_slice(LEGACY_SKETCH_MARKER);

    assert!(legacy_compact_profile_line(&payload, 0));
    let entities = sketch_input_entities(&payload, "lane");
    assert_eq!(entities.len(), 1);
    assert_eq!(entities[0].kind(), SketchInputKind::LineOrCircle);

    payload[23..27].copy_from_slice(&[0x04, 0x00, 0x02, 0x00]);
    assert!(!legacy_compact_profile_line(&payload, 0));
    assert_eq!(
        sketch_input_entities(&payload, "lane")[0].kind(),
        SketchInputKind::Arc
    );

    payload[23..27].copy_from_slice(&[0x05, 0x00, 0x01, 0x00]);
    payload.resize(96 + LEGACY_SKETCH_MARKER.len(), 0);
    payload[72..96].fill(0);
    set_fields(&mut payload, "@82 u16:2 @88 u32:3 u32:1");
    payload[96..].copy_from_slice(LEGACY_SKETCH_MARKER);
    assert!(legacy_compact_profile_line(&payload, 0));
    assert_eq!(
        sketch_input_entities(&payload, "lane")[0].kind(),
        SketchInputKind::LineOrCircle
    );

    payload[82..84].copy_from_slice(&10u16.to_le_bytes());
    assert!(legacy_compact_profile_line(&payload, 0));
    payload[82..84].copy_from_slice(&0u16.to_le_bytes());
    assert!(!legacy_compact_profile_line(&payload, 0));
    payload[82..84].copy_from_slice(&u16::MAX.to_le_bytes());
    assert!(!legacy_compact_profile_line(&payload, 0));
}

#[test]
fn compact_legacy_bounded_curve_can_use_direct_point_ids() {
    let mut payload = marker_payload(LEGACY_SKETCH_MARKER, 84 + LEGACY_SKETCH_MARKER.len());
    set_fields(
        &mut payload,
        "@17 u32:2 @23 04 00 02 00 01 00 u16:1 00 00 80 bf 00 00 04 00 @48 f64:1.0 u16:7 \
             u16:10 u32:1 f64:-1.0",
    );
    payload[84..].copy_from_slice(LEGACY_SKETCH_MARKER);
    let entity = |id: &str, object_index, coordinates_m: Option<[f64; 2]>, kind| {
        lane_marker(id, "profile", 0, 0, kind, coordinates_m).with_test_identity(object_index, None)
    };
    let entities = [
        entity("curve", Some(1), None, SketchInputKind::Arc),
        entity("start", Some(7), Some([-1.0, 0.0]), SketchInputKind::Point),
        entity("end", Some(10), Some([1.0, 0.0]), SketchInputKind::Point),
        entity(
            "one-based-start",
            Some(8),
            Some([0.0, 1.0]),
            SketchInputKind::Point,
        ),
    ];
    let markers = entities.iter().collect::<Vec<_>>();

    let endpoints = legacy_compact_direct_endpoint_markers(&payload, 0, &entities[0], &markers);
    assert_eq!(
        endpoints
            .iter()
            .map(|endpoint| endpoint.id())
            .collect::<Vec<_>>(),
        ["start", "end"]
    );
    assert_eq!(
        roster_curve_endpoint_markers(&payload, &entities[0], &markers)
            .iter()
            .map(|endpoint| endpoint.id())
            .collect::<Vec<_>>(),
        ["start", "end"]
    );

    payload.resize(104 + LEGACY_SKETCH_MARKER.len(), 0);
    payload[23..27].copy_from_slice(&[0x05, 0x00, 0x01, 0x00]);
    payload[72..76].copy_from_slice(&1i32.to_le_bytes());
    payload[76..104].fill(0);
    for relative in (78..94).step_by(4) {
        payload[relative..relative + 4].copy_from_slice(&(-2i32).to_le_bytes());
    }
    payload[96..100].copy_from_slice(&3u32.to_le_bytes());
    payload[100..104].copy_from_slice(&2u32.to_le_bytes());
    payload[104..].copy_from_slice(LEGACY_SKETCH_MARKER);
    let endpoints =
        legacy_marker104_arc_endpoints(&payload, &entities[0], &markers).expect("endpoints");
    assert_eq!(
        endpoints.map(crate::records::SketchInputEntity::id),
        ["start", "end"]
    );
    assert_eq!(
        super::legacy_marker104_arc_center(&payload, &entities[0], &markers, endpoints),
        Some([0.0, 1.0])
    );
}
mod indexed_arc_centers;
