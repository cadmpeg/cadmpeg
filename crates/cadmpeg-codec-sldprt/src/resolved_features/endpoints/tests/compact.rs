//! Compact and current-generation curve endpoint tests.

use crate::records::{SketchInputEntity, SketchInputKind, SketchInputLink, SketchRelationKind};
use crate::resolved_features::endpoints::output_curve_endpoint_markers;
use crate::test_support::sketch_records::lane_marker;
use std::collections::HashMap;

fn linked_marker(
    id: &str,
    kind: SketchInputKind,
    object_index: Option<u32>,
    coordinates_m: Option<[f64; 2]>,
    links: Vec<SketchInputLink>,
) -> SketchInputEntity {
    let mut marker = lane_marker(id, "feature", 0, 0, kind, coordinates_m)
        .with_test_identity(object_index, None);
    marker.links = crate::records::SketchInputLinks::new(0, links);
    marker
}

fn link(local_id: u16, to: &SketchInputEntity) -> SketchInputLink {
    SketchInputLink {
        local_id,
        entity_ref: to.id().to_string(),
    }
}

fn one_ended_line() -> [SketchInputEntity; 4] {
    let point = |id, object_index, u| {
        linked_marker(
            id,
            SketchInputKind::Point,
            Some(object_index),
            Some([u, 0.0]),
            Vec::new(),
        )
    };
    let first = point("first", 1, 0.0);
    let second = point("second", 2, 1.0);
    let third = point("third", 3, 2.0);
    let line = linked_marker(
        "line",
        SketchInputKind::LineOrCircle,
        Some(4),
        None,
        vec![link(2, &second)],
    );
    [first, second, third, line]
}

fn radius_relation(
    id: &str,
    line: &SketchInputEntity,
    other: &SketchInputEntity,
    second: &SketchInputEntity,
) -> SketchInputEntity {
    linked_marker(
        id,
        SketchInputKind::Relation(SketchRelationKind::Radius),
        line.object_index(),
        None,
        vec![link(1, other), link(2, second)],
    )
}

fn output_endpoints<'a>(
    line: &'a SketchInputEntity,
    markers: &[&'a SketchInputEntity],
) -> Vec<&'a str> {
    let markers_by_id = markers
        .iter()
        .map(|&marker| (marker.id(), marker))
        .collect::<HashMap<_, _>>();
    output_curve_endpoint_markers(&[], line, &markers_by_id, markers)
        .into_iter()
        .map(crate::records::SketchInputEntity::id)
        .collect()
}

#[test]
fn one_ended_line_uses_its_same_index_radius_relation_pair() {
    let [first, second, third, line] = one_ended_line();
    let radius = radius_relation("radius", &line, &first, &second);
    let markers = [&first, &second, &third, &line, &radius];

    assert_eq!(output_endpoints(&line, &markers), ["first", "second"]);

    let competing = radius_relation("competing", &line, &third, &second);
    let markers = [&first, &second, &third, &line, &radius, &competing];
    assert_ne!(output_endpoints(&line, &markers).len(), 2);
}

#[test]
fn direct_compact_selected_axis_and_siblings_accept_equal_endpoints() {
    use crate::resolved_features::endpoints::{
        current_compact_roster_selected_axis, legacy_direct_compact_selected_axis_endpoint_indices,
    };
    use crate::resolved_features::{
        LEGACY_EXTENDED_SKETCH_MARKER, LEGACY_SKETCH_MARKER, SKETCH_MARKER,
    };

    fn head64(
        prefix: &[u8],
        native_code: u32,
        locus: [u8; 4],
        role: u16,
        state: u16,
        selector: u8,
        len: usize,
    ) -> Vec<u8> {
        let mut payload = vec![0u8; len + SKETCH_MARKER.len()];
        payload[..prefix.len()].copy_from_slice(prefix);
        payload[5..13].fill(0xff);
        payload[13..17].copy_from_slice(&[0x00, 0x00, 0x80, 0xbf]);
        payload[17..21].copy_from_slice(&native_code.to_le_bytes());
        payload[23..27].copy_from_slice(&locus);
        payload[27..29].copy_from_slice(&role.to_le_bytes());
        payload[29..31].copy_from_slice(&state.to_le_bytes());
        payload[31..39].copy_from_slice(&[0x00, 0x00, 0x80, 0xbf, 0x00, 0x00, selector, 0x00]);
        payload[48..56].copy_from_slice(&1.0f64.to_le_bytes());
        payload[len..].copy_from_slice(SKETCH_MARKER);
        payload
    }

    let profile = [0x04, 0x00, 0x02, 0x00];
    let geometry = [0x05, 0x00, 0x01, 0x00];

    let mut direct = head64(LEGACY_SKETCH_MARKER, 2, profile, 2, 0, 0x0c, 84);
    direct[56..58].copy_from_slice(&1u16.to_le_bytes());
    direct[58..60].copy_from_slice(&1u16.to_le_bytes());
    direct[64..72].copy_from_slice(&(-1.0f64).to_le_bytes());
    direct[72..80].copy_from_slice(&[0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00]);
    direct[80..84].copy_from_slice(&7u32.to_le_bytes());
    assert_eq!(
        legacy_direct_compact_selected_axis_endpoint_indices(&direct, 0),
        Some([1, 1])
    );

    let mut current = head64(SKETCH_MARKER, 0, profile, 2, 0, 0x0d, 84);
    current[56..58].copy_from_slice(&1u16.to_le_bytes());
    current[58..60].copy_from_slice(&1u16.to_le_bytes());
    current[64..72].copy_from_slice(&(-1.0f64).to_le_bytes());
    assert!(current_compact_roster_selected_axis(&current, 0));

    let mut ext96 = head64(LEGACY_EXTENDED_SKETCH_MARKER, 2, profile, 1, 0, 0x0c, 96);
    ext96[56..58].copy_from_slice(&1u16.to_le_bytes());
    ext96[58..60].copy_from_slice(&1u16.to_le_bytes());
    ext96[64..72].copy_from_slice(&(-1.0f64).to_le_bytes());
    ext96[82..84].copy_from_slice(&3u16.to_le_bytes());
    ext96[88..92].copy_from_slice(&3u32.to_le_bytes());
    ext96[92..96].copy_from_slice(&1u32.to_le_bytes());
    assert_eq!(
        crate::resolved_features::endpoints::extended_compact_96_selected_axis_endpoint_indices(
            &ext96, 0
        ),
        Some([2, 2])
    );

    let mut coord = head64(LEGACY_SKETCH_MARKER, 0, geometry, 2, 0, 0x0d, 92);
    coord[64..66].copy_from_slice(&1u16.to_le_bytes());
    coord[66..68].copy_from_slice(&1u16.to_le_bytes());
    coord[72..80].copy_from_slice(&(-1.0f64).to_le_bytes());
    assert_eq!(
        crate::resolved_features::endpoints::legacy_coordinate_roster_selected_axis_endpoint_indices(
            &coord, 0
        ),
        Some([2, 2])
    );

    let mut prof = head64(LEGACY_SKETCH_MARKER, 2, profile, 2, 0, 0x0c, 92);
    prof[64..66].copy_from_slice(&1u16.to_le_bytes());
    prof[66..68].copy_from_slice(&1u16.to_le_bytes());
    prof[72..80].copy_from_slice(&(-1.0f64).to_le_bytes());
    prof[80..84].copy_from_slice(&[0x00, 0x00, 0x01, 0x00]);
    assert_eq!(
        crate::resolved_features::endpoints::legacy_profile_roster_selected_axis_endpoint_indices(
            &prof, 0
        ),
        Some([2, 2])
    );
}

/// The stored radial ordinal counts all markers of the feature in offset order,
/// so a marker without coordinates ahead of the centre counts too.
#[test]
fn a_compact_circle_counts_every_marker_of_its_feature_to_its_radial_point() {
    use crate::records::SketchInputKind;
    use crate::test_support::sketch_records::lane_marker;

    let mut payload = vec![0; 30];
    for at in [0, 10, 20] {
        payload[at..at + 5].copy_from_slice(&[0xff, 0xff, 0x07, 0x00, 0x01]);
    }
    let circle_at = payload.len();
    let mut record = vec![0; 131];
    let mut put = |at: usize, bytes: &[u8]| record[at..at + bytes.len()].copy_from_slice(bytes);
    put(0, &[0xff, 0xff, 0x07, 0x00, 0x01]);
    put(5, &[0xff; 8]);
    put(13, &1u32.to_le_bytes());
    put(19, &[0x04, 0x00, 0x02, 0x00]);
    put(23, &1u16.to_le_bytes());
    put(25, &1u16.to_le_bytes());
    put(31, &[0x04]);
    put(42, &2u16.to_le_bytes());
    put(44, &2u16.to_le_bytes());
    put(46, &1u32.to_le_bytes());
    put(50, &(-1.0f64).to_le_bytes());
    put(58, &1u32.to_le_bytes());
    for at in [64, 68, 72, 76] {
        put(at, &(-2i32).to_le_bytes());
    }
    put(112, &4u16.to_le_bytes());
    put(114, &[0xff, 0xff, 0x01, 0x00]);
    put(118, &11u16.to_le_bytes());
    put(120, b"sgCircleDim");
    payload.extend_from_slice(&record);

    let point = |id: &str, ordinal: u32, offset: usize, place| {
        lane_marker(
            id,
            "sketch",
            ordinal,
            u64::try_from(offset).unwrap(),
            SketchInputKind::Point,
            place,
        )
    };
    let unplaced = point("unplaced", 0, 0, None);
    let center = point("center", 1, 10, Some([0.0, 0.0]));
    let radial = point("radial", 2, 20, Some([3.0, 4.0]));
    let circle = lane_marker(
        "circle",
        "sketch",
        3,
        u64::try_from(circle_at).unwrap(),
        SketchInputKind::LineOrCircle,
        None,
    );
    let markers = [&unplaced, &center, &radial, &circle];
    assert_eq!(
        super::super::compact_legacy_profile_full_circle(&payload, &circle, &markers),
        Some(([0.0, 0.0], 5.0))
    );
}
