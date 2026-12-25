use crate::records::SketchInputKind;
use crate::resolved_features::markers::indexed_profile_vertex;
use crate::resolved_features::markers::legacy_extended_profile_curve_kind;
use crate::resolved_features::markers::marker_coordinates;
use crate::resolved_features::markers::marker_is_geometry_locus;
use crate::resolved_features::selections::coordinate_marker_local_links;
use crate::resolved_features::LEGACY_EXTENDED_SKETCH_MARKER;
use crate::resolved_features::SKETCH_MARKER;
use crate::test_support::sketch_records::marker_payload;
use cadmpeg_test_support::bytes::set_fields;

use super::super::raw2;
#[test]
fn indexed_profile_framing_distinguishes_vertices_lines_and_arcs() {
    let mut vertex = vec![0; 74];
    vertex[..LEGACY_EXTENDED_SKETCH_MARKER.len()].copy_from_slice(LEGACY_EXTENDED_SKETCH_MARKER);
    vertex[5..13].fill(0xff);
    set_fields(
        &mut vertex,
        "@13 00 00 80 bf u32:1 @23 04 00 02 00 u16:1 @56 1e 00 f64:0.025 f64:0.01",
    );
    assert!(indexed_profile_vertex(&vertex, 0));
    assert_eq!(raw2(marker_coordinates(&vertex, 0)), Some([0.025, 0.01]));
    vertex[..SKETCH_MARKER.len()].copy_from_slice(SKETCH_MARKER);
    assert!(indexed_profile_vertex(&vertex, 0));
    assert_eq!(raw2(marker_coordinates(&vertex, 0)), Some([0.025, 0.01]));
    vertex.resize(112 + LEGACY_EXTENDED_SKETCH_MARKER.len(), 0);
    vertex[..LEGACY_EXTENDED_SKETCH_MARKER.len()].copy_from_slice(LEGACY_EXTENDED_SKETCH_MARKER);
    set_fields(
        &mut vertex,
        "@17 u32:4 @23 04 00 02 00 01 00 01 00 @64 1e 00 @31 00 00 80 bf 00 00 04 00 @48 \
             f64:1.0 @68 u32:1 f64:-1.0",
    );
    vertex[80..84].copy_from_slice(&u32::MAX.to_le_bytes());
    vertex[84..86].copy_from_slice(&1u16.to_le_bytes());
    for offset in (86..102).step_by(4) {
        vertex[offset..offset + 4].copy_from_slice(&(-2i32).to_le_bytes());
    }
    vertex[112..112 + LEGACY_EXTENDED_SKETCH_MARKER.len()]
        .copy_from_slice(LEGACY_EXTENDED_SKETCH_MARKER);
    assert_eq!(raw2(marker_coordinates(&vertex, 0)), None);

    let mut curve = vec![0; 84 + 39];
    curve[..LEGACY_EXTENDED_SKETCH_MARKER.len()].copy_from_slice(LEGACY_EXTENDED_SKETCH_MARKER);
    curve[5..13].fill(0xff);
    set_fields(
        &mut curve,
        "@13 00 00 80 bf @23 04 00 02 00 u16:1 @60 u32:1",
    );
    curve[84..84 + LEGACY_EXTENDED_SKETCH_MARKER.len()]
        .copy_from_slice(LEGACY_EXTENDED_SKETCH_MARKER);
    curve[89..97].fill(0xff);
    curve[97..101].copy_from_slice(&[0x00, 0x00, 0x80, 0xbf]);
    assert_eq!(
        legacy_extended_profile_curve_kind(&curve, 0),
        Some(SketchInputKind::LineOrCircle)
    );
    curve[23..27].copy_from_slice(&[0x05, 0x00, 0x01, 0x00]);
    assert_eq!(
        legacy_extended_profile_curve_kind(&curve, 0),
        Some(SketchInputKind::LineOrCircle)
    );
    curve[23..27].copy_from_slice(&[0x04, 0x00, 0x02, 0x00]);
    curve[89..93].copy_from_slice(&[0xff, 0xff, 0x04, 0x00]);
    assert_eq!(
        legacy_extended_profile_curve_kind(&curve, 0),
        Some(SketchInputKind::Arc)
    );
}

#[test]
fn selector44_terminal_indexed_curve_is_a_line() {
    let mut curve = marker_payload(LEGACY_EXTENDED_SKETCH_MARKER, 170);
    set_fields(
        &mut curve,
        "@23 05 00 01 00 01 00 01 00 00 00 80 bf 00 00 44 00 @48 f64:1.0 u16:0 u16:1 u32:1 \
             f64:-1.0 @142 08 80 @154 01 00 01 00 02 00 00 00 03 00 00 00 02 00 00 00",
    );

    assert_eq!(
        legacy_extended_profile_curve_kind(&curve, 0),
        Some(SketchInputKind::LineOrCircle)
    );
    curve[37] = 0x04;
    assert_eq!(legacy_extended_profile_curve_kind(&curve, 0), None);
}

#[test]
fn geometry_locus_role_excludes_display_handles() {
    let mut payload = vec![0; 27];
    payload[23..27].copy_from_slice(&[0x05, 0x00, 0x01, 0x00]);
    assert!(marker_is_geometry_locus(&payload, 0));
    payload[23..27].copy_from_slice(&[0x04, 0x00, 0x02, 0x00]);
    assert!(!marker_is_geometry_locus(&payload, 0));
    payload[23..27].copy_from_slice(&[0x05, 0x00, 0x02, 0x00]);
    assert!(!marker_is_geometry_locus(&payload, 0));
}

#[test]
fn coordinate_marker_links_are_sentinel_terminated_reference_cells() {
    let mut payload = vec![0; 118];
    payload[5..13].fill(0xff);
    set_fields(
        &mut payload,
        "@13 00 00 80 bf @64 1e 00 f64:1.25 f64:-2.5 @84 u16:3",
    );
    for (index, local_id) in [7u16, 11].into_iter().enumerate() {
        let start = 86 + index * 12;
        payload[start..start + 2].copy_from_slice(&0x8386u16.to_le_bytes());
        payload[start + 2..start + 4].copy_from_slice(&local_id.to_le_bytes());
        payload[start + 4..start + 8].fill(0xff);
    }
    payload[112..116].copy_from_slice(&[0xfe, 0xff, 0xff, 0xff]);
    assert_eq!(
        coordinate_marker_local_links(&payload, 0),
        Some((vec![7, 11], 0x8386))
    );
    for start in [86, 98] {
        payload[start..start + 2].copy_from_slice(&0xbc87u16.to_le_bytes());
    }
    assert_eq!(
        coordinate_marker_local_links(&payload, 0),
        Some((vec![7, 11], 0xbc87))
    );
    payload[98] ^= 1;
    assert_eq!(coordinate_marker_local_links(&payload, 0), None);
}
