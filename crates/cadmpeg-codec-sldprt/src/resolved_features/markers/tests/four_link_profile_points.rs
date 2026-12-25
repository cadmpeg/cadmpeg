//! Tests for the current four-link profile-point carrier.

use super::super::super::SKETCH_MARKER;
use super::{raw2, raw_link};
use crate::records::{SketchInputEntity, SketchInputKind};
use crate::resolved_features::markers::current_reverse_incidence_endpoint_offsets;
use crate::resolved_features::markers::linked_profile_point;
use crate::resolved_features::markers::marker_coordinates;
use crate::resolved_features::markers::sketch_input_entities;
use cadmpeg_test_support::bytes::set_fields;

#[test]
fn current_four_link_profile_point_decodes_and_drives_reverse_incidence() {
    let line = 4;
    let first = line + 84;
    let second = first + 154;
    let end = second + 154;
    let long = end;
    let long_end = long + 158;
    let mut payload = vec![0; long_end + SKETCH_MARKER.len()];
    payload[..line].copy_from_slice(&20u32.to_le_bytes());

    payload[line..line + SKETCH_MARKER.len()].copy_from_slice(SKETCH_MARKER);
    payload[line + 5..line + 13].fill(0xff);
    set_fields(
        &mut payload[line..],
        "@13 00 00 80 bf u32:1 @23 04 00 02 00 01 00 @31 00 00 80 bf 00 00 04 00 @48 f64:1.0 \
             02 00 05 00 u32:1 f64:-1.0",
    );

    for (offset, object_index, local_id, coordinates, linked_curves) in [
        (first, 31u32, 32u32, [1.0f64, 2.0], [20u16, 20u16]),
        (second, 32u32, 41u32, [3.0f64, 4.0], [20u16, 20u16]),
    ] {
        payload[offset - 4..offset].copy_from_slice(&object_index.to_le_bytes());
        payload[offset..offset + SKETCH_MARKER.len()].copy_from_slice(SKETCH_MARKER);
        payload[offset + 5..offset + 13].fill(0xff);
        set_fields(
            &mut payload[offset..],
            "@13 00 00 80 bf u32:0 @23 04 00 02 00 01 00 @31 00 00 80 bf 00 00 04 00 @48 \
                 f64:1.0 1e 00",
        );
        payload[offset + 58..offset + 66].copy_from_slice(&coordinates[0].to_le_bytes());
        payload[offset + 66..offset + 74].copy_from_slice(&coordinates[1].to_le_bytes());
        payload[offset + 76..offset + 78].copy_from_slice(&4u16.to_le_bytes());
        for (cell, linked_curve) in [(78, linked_curves[0]), (90, linked_curves[1])] {
            payload[offset + cell..offset + cell + 2].copy_from_slice(&0x815au16.to_le_bytes());
            payload[offset + cell + 2..offset + cell + 4]
                .copy_from_slice(&linked_curve.to_le_bytes());
            payload[offset + cell + 4..offset + cell + 8].fill(0xff);
        }
        payload[offset + 102..offset + 108].copy_from_slice(&[0x00, 0x00, 0xfe, 0xff, 0xff, 0xff]);
        payload[offset + 142..offset + 144].copy_from_slice(&[0x02, 0x00]);
        payload[offset + 150..offset + 154].copy_from_slice(&local_id.to_le_bytes());
    }
    payload[long - 4..long].copy_from_slice(&42u32.to_le_bytes());
    payload[long..long + SKETCH_MARKER.len()].copy_from_slice(SKETCH_MARKER);
    payload[long + 5..long + 13].fill(0xff);
    set_fields(
        &mut payload[long..],
        "@13 00 00 80 bf @23 04 00 02 00 01 00 @31 00 00 80 bf 00 00 04 00 @48 f64:1.0 1e 00 \
             f64:5.0 f64:6.0 @76 u16:4",
    );
    for (cell, linked_curve) in [(78, 20u16), (90, 20u16)] {
        payload[long + cell..long + cell + 2].copy_from_slice(&0x815au16.to_le_bytes());
        payload[long + cell + 2..long + cell + 4].copy_from_slice(&linked_curve.to_le_bytes());
        payload[long + cell + 4..long + cell + 8].fill(0xff);
    }
    set_fields(
        &mut payload[long..],
        "@102 00 00 fe ff ff ff @142 02 00 u32:42 @154 u32:1",
    );
    payload[long_end..].copy_from_slice(SKETCH_MARKER);

    assert_eq!(
        raw_link(linked_profile_point(&payload, first)),
        Some(([1.0, 2.0], [(0x815a, 20), (0x815a, 20)]))
    );
    assert_eq!(raw2(marker_coordinates(&payload, first)), Some([1.0, 2.0]));
    assert_eq!(
        raw_link(linked_profile_point(&payload, long)),
        Some(([5.0, 6.0], [(0x815a, 20), (0x815a, 20)]))
    );
    let entities = sketch_input_entities(&payload, "lane");
    let first_entity = entities
        .iter()
        .find(|entity| entity.offset() == cadmpeg_core::decode::u64_from_index(first))
        .expect("first linked profile point");
    assert_eq!(first_entity.kind(), SketchInputKind::Point);
    assert_eq!(
        first_entity
            .coordinates_m
            .map(cadmpeg_ir::units::FiniteVector::get),
        Some([1.0, 2.0])
    );
    assert_eq!(first_entity.local_id(), Some(32));

    let curve = {
        let marker_id: String = "curve".into();
        let marker_parent: String = "lane".into();
        let mut constructed_marker = SketchInputEntity::new(
            marker_id,
            marker_parent,
            0,
            cadmpeg_core::decode::u64_from_index(line),
            SketchInputKind::LineOrCircle,
        );
        constructed_marker.feature_ref = Some("profile".into());
        constructed_marker = constructed_marker.with_test_identity(Some(20), None);
        constructed_marker.state_value = cadmpeg_ir::scalar::FiniteReal::new(1.0);
        constructed_marker.coordinates_m = None;
        constructed_marker.links = None;
        constructed_marker
    };
    let point = |id: &str, offset| {
        let marker_id: String = id.into();
        let marker_parent: String = "lane".into();
        let mut constructed_marker =
            SketchInputEntity::new(marker_id, marker_parent, 0, offset, SketchInputKind::Point);
        constructed_marker.feature_ref = Some("profile".into());
        constructed_marker.state_value = cadmpeg_ir::scalar::FiniteReal::new(1.0);
        constructed_marker.coordinates_m = None;
        constructed_marker.links = None;
        constructed_marker
    };
    let markers = [
        curve.clone(),
        point("first", cadmpeg_core::decode::u64_from_index(first)),
        point("second", cadmpeg_core::decode::u64_from_index(second)),
    ];
    let marker_refs = markers.iter().collect::<Vec<_>>();
    assert_eq!(
        current_reverse_incidence_endpoint_offsets(&payload, &curve, &marker_refs),
        Some([
            cadmpeg_core::decode::u64_from_index(first),
            cadmpeg_core::decode::u64_from_index(second)
        ])
    );

    payload[first + 76..first + 78].copy_from_slice(&5u16.to_le_bytes());
    assert!(raw_link(linked_profile_point(&payload, first)).is_none());
}
