//! Tests for the `write_prepare` module.

use super::super::markers::spatial_vertex_coordinates;
use super::super::SPATIAL_VERTEX_PREFIX;
use super::{first_marker_offsets_by_id, spatial_vertex_coordinate_offset, write_coordinates};
use crate::records::{SketchInputEntity, SketchInputKind};
use cadmpeg_ir::math::Point3;

/// One spatial vertex record of a feature-input lane (sldprt.md, spatial
/// sketches): its prefix, the `0e 00` at +43 and the point at +45.
fn append_spatial_vertex(payload: &mut Vec<u8>, point: Point3) {
    let start = payload.len();
    payload.resize(start + 69, 0);
    payload[start..start + SPATIAL_VERTEX_PREFIX.len()].copy_from_slice(SPATIAL_VERTEX_PREFIX);
    payload[start + 43..start + 45].copy_from_slice(&[0x0e, 0x00]);
    payload[start + 45..start + 53].copy_from_slice(&point.x.to_le_bytes());
    payload[start + 53..start + 61].copy_from_slice(&point.y.to_le_bytes());
    payload[start + 61..start + 69].copy_from_slice(&point.z.to_le_bytes());
}

#[test]
fn spatial_vertex_patch_preserves_record_shape_and_order() {
    let first = Point3::new(1.0, 2.0, 3.0);
    let second = Point3::new(4.0, 5.0, 6.0);
    let mut payload = Vec::new();
    append_spatial_vertex(&mut payload, first);
    append_spatial_vertex(&mut payload, second);

    let replacement = Point3::new(-7.5, 8.25, 9.0);
    let at = spatial_vertex_coordinate_offset(&payload, 0).expect("valid vertex");
    write_coordinates(
        &mut payload,
        at,
        [replacement.x, replacement.y, replacement.z],
    );

    assert_eq!(
        spatial_vertex_coordinates(&payload),
        vec![
            cadmpeg_ir::units::FinitePoint3::new(replacement).expect("finite replacement"),
            cadmpeg_ir::units::FinitePoint3::new(second).expect("finite second point"),
        ]
    );
    assert_eq!(payload.len(), 138);
}

#[test]
fn marker_offset_index_matches_the_per_lane_marker_scan() {
    let mut state = 0x2545_f491_u64;
    let mut next = |bound: u64| {
        state = state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (state >> 33) % bound
    };
    for _ in 0..64 {
        let lanes = (0..next(5))
            .map(|_| {
                (0..next(30))
                    .map(|ordinal| {
                        SketchInputEntity::new(
                            format!("marker-{}", next(12)),
                            "lane",
                            u32::try_from(ordinal).unwrap(),
                            next(500),
                            SketchInputKind::Point,
                        )
                    })
                    .collect::<Vec<_>>()
            })
            .collect::<Vec<_>>();
        let indexed = first_marker_offsets_by_id(lanes.iter().map(Vec::as_slice));
        for id in (0..13).map(|id| format!("marker-{id}")) {
            let scanned = lanes
                .iter()
                .enumerate()
                .filter_map(|(lane_index, markers)| {
                    let marker = markers.iter().find(|marker| marker.id() == id)?;
                    Some((lane_index, marker.offset()))
                })
                .collect::<Vec<_>>();
            assert_eq!(
                indexed.get(&id).cloned().unwrap_or_default(),
                scanned,
                "{id}"
            );
        }
    }
}
