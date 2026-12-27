//! Tests for the `write_prepare` module.

use super::first_marker_offsets_by_id;
use crate::records::{SketchInputEntity, SketchInputKind};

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
