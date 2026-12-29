// SPDX-License-Identifier: Apache-2.0
//! Two picked parts beside a line that was moved after the pick.

use super::ring_before_cap::{line, SketchPoint};
use super::*;
use crate::design::extrude_travel::TravelSides;
use crate::design::profile_select::cap_regions::material::tests::{body, Block};
use crate::design::profiles::{PlanarProfileRef, ProfileRef};
use crate::loss::F3dLossCode;
use crate::test_support::extrusion::distance;
use crate::test_support::history::linked_state;
use cadmpeg_core::json;
use cadmpeg_f3d_native::records::feature::extrude::DesignExtrudeOperation;
use std::collections::BTreeSet;

type Member = (u64, u32, [u32; 2]);

const BLOCK_LEFT: u64 = 103;
const BLOCK_BOTTOM: u64 = 106;
/// The right side of the block. At the pick it lay farther to the left, across
/// `UPPER`.
const MOVED: u64 = 109;
const BLOCK_TOP: u64 = 112;
/// The curve of the rings that `MOVED` no longer meets.
const UPPER: u64 = 121;
const INNER: u64 = 124;
const LOWER: u64 = 127;
const RIGHT: u64 = 130;
const TOP: u64 = 133;
const DIVIDER: u64 = 136;

const SEGMENTS: [(u64, SketchPoint, SketchPoint); 10] = [
    (BLOCK_LEFT, (0.0, 10.0), (0.0, 0.0)),
    (BLOCK_BOTTOM, (0.0, 0.0), (10.0, 0.0)),
    (MOVED, (10.0, 0.0), (10.0, 10.0)),
    (BLOCK_TOP, (10.0, 10.0), (0.0, 10.0)),
    (UPPER, (0.0, 6.0), (8.0, 6.0)),
    (INNER, (8.0, 6.0), (8.0, -4.0)),
    (LOWER, (8.0, -4.0), (16.0, -4.0)),
    (RIGHT, (16.0, -4.0), (16.0, 8.0)),
    (TOP, (16.0, 8.0), (0.0, 8.0)),
    (DIVIDER, (12.0, -6.0), (12.0, 9.0)),
];

const OUTLINE: [Member; 6] = [
    (MOVED, 1, [2, 3]),
    (UPPER, 0, [2, 2]),
    (INNER, 0, [1, 1]),
    (LOWER, 0, [1, 1]),
    (RIGHT, 0, [1, 1]),
    (TOP, 0, [1, 2]),
];
const LEFT_PART: [Member; 6] = [
    (MOVED, 1, [2, 3]),
    (UPPER, 0, [2, 2]),
    (INNER, 0, [1, 1]),
    (LOWER, 0, [1, 2]),
    (DIVIDER, 0, [2, 3]),
    (TOP, 0, [2, 3]),
];
const RIGHT_PART: [Member; 4] = [
    (LOWER, 0, [2, 2]),
    (RIGHT, 0, [1, 1]),
    (TOP, 0, [1, 2]),
    (DIVIDER, 1, [2, 3]),
];

fn members(entries: &[Member]) -> serde_json::Value {
    let members = entries
        .iter()
        .map(|(id, direction, [piece, pieces])| {
            json!({
                "kind": 3, "kind_offset": 0, "curve_primary_id": id, "curve_primary_id_offset": 4,
                "incidence_words": [0, 0, 0, direction, piece, pieces, 0, 0],
                "incidence_words_offset": 8,
            })
        })
        .collect::<Vec<_>>();
    json!({
        "region_ordinal": 0, "hole": false, "member_count_offset": 340, "members": members,
    })
}

/// A Join adds the two parts beside a block that stays.
fn bind(left_part: &[Member]) -> (ProfileRef, Vec<cadmpeg_ir::report::loss::LossNote>) {
    let shapes = SEGMENTS.map(|(id, start, end)| (id, line(start, end)));
    let parts = [left_part, &RIGHT_PART].map(
        |part| json!({"region_ordinal": 0, "loop_count_offset": 500, "loops": [members(part)]}),
    );
    let scope = typed_part_scope(&[members(&OUTLINE)], &parts);
    let block = |slot, x, y| Block {
        slot,
        x,
        y,
        bottom: 0.0,
        tops: [3.0, 3.0],
    };
    let old = block(10, [0.0, 10.0], [0.0, 10.0]);
    let added = [
        block(11, [10.0, 16.0], [0.0, 8.0]),
        block(12, [8.0, 16.0], [-4.0, 0.0]),
    ];
    let mut state = linked_state(2, Some(1));
    state.1 = Some(body(&[old, added[0], added[1]]));
    let mut previous = linked_state(1, None);
    previous.1 = Some(body(&[old]));
    let (profile, _, losses) = bind_changed_region(
        &ProfileGeometryWork::new(),
        &shapes,
        &[BLOCK_LEFT, BLOCK_BOTTOM, MOVED, BLOCK_TOP],
        vec![state, previous],
        &scope,
        1.0e-7,
        |extrusion| {
            extrusion.travel.operation = DesignExtrudeOperation::Join;
            extrusion.travel.sides = TravelSides::One(distance(3.0));
        },
    );
    (profile, losses)
}

fn curves(ids: &[u64]) -> BTreeSet<String> {
    let sketch = neutral_sketch_id(&placement());
    ids.iter()
        .map(|id| neutral_sketch_curve_id(&sketch, *id, 0).as_str().to_owned())
        .collect()
}

#[test]
fn picked_parts_hold_when_their_common_outline_shows_the_curve_that_left() {
    let (profile, losses) = bind(&LEFT_PART);
    let ProfileRef::Planar(PlanarProfileRef::SketchRegions { regions, .. }) = &profile else {
        panic!("regions: {profile:?} {losses:?}");
    };
    let mut outlines = regions
        .as_slice()
        .iter()
        .map(|region| {
            region
                .trimmed_uses()
                .map(|use_| use_.entity.as_str().to_owned())
                .collect::<BTreeSet<_>>()
        })
        .collect::<Vec<_>>();
    outlines.sort();
    let mut expected = [
        curves(&[MOVED, BLOCK_BOTTOM, INNER, LOWER, DIVIDER, TOP]),
        curves(&[LOWER, RIGHT, TOP, DIVIDER]),
    ];
    expected.sort();
    assert_eq!(outlines, expected);
    let loss = losses
        .iter()
        .find(|loss| loss.code == F3dLossCode::FeatureProfileTransitionRegionAssumed.kind())
        .unwrap();
    assert!(loss.message.contains("left its ring"), "{loss:?}");
}

/// The bottom side of the block takes the place of the curve that left. When a
/// ring names it, it was there at the pick, and the transition shows no edit. The
/// reading of rings with changed curves then takes the parts.
#[test]
fn a_named_curve_in_the_place_of_a_ring_curve_shows_no_edit_of_the_outline() {
    let mut named = LEFT_PART.to_vec();
    named.push((BLOCK_BOTTOM, 0, [1, 1]));
    let (_, losses) = bind(&named);
    let charges = |code: F3dLossCode| losses.iter().any(|loss| loss.code == code.kind());
    assert!(
        !charges(F3dLossCode::FeatureProfileTransitionRegionAssumed),
        "{losses:?}"
    );
    assert!(
        charges(F3dLossCode::FeatureProfileChangedCurveAssumed),
        "{losses:?}"
    );
}
