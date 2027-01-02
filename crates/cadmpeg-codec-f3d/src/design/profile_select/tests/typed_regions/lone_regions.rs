// SPDX-License-Identifier: Apache-2.0
//! A pocket whose stored ring names a curve that the Sketch does not hold.

use super::ring_before_cap::{line, SketchPoint};
use super::*;
use crate::design::extrude_travel::{TravelEnd, TravelSides};
use crate::design::extrusions::AbsentProfileCurves;
use crate::design::profile_select::cap_regions::material::tests::{body, Block};
use crate::design::profiles::{PlanarProfileRef, ProfileRef};
use crate::loss::F3dLossCode;
use crate::test_support::history::linked_state;
use cadmpeg_core::json;
use cadmpeg_f3d_native::records::feature::extrude::DesignExtrudeOperation;
use std::collections::BTreeSet;

type Member = (u64, [u32; 2]);

const BOTTOM: u64 = 103;
const RIGHT: u64 = 106;
const TOP: u64 = 109;
const LEFT: u64 = 112;
const FIRST: u64 = 115;
const SECOND: u64 = 118;
/// The sides of a square beside the three cells.
const BESIDE: [u64; 4] = [121, 124, 127, 130];
const LOST: u64 = 133;

const SEGMENTS: [(u64, SketchPoint, SketchPoint); 10] = [
    (BOTTOM, (0.0, 0.0), (30.0, 0.0)),
    (RIGHT, (30.0, 0.0), (30.0, 10.0)),
    (TOP, (30.0, 10.0), (0.0, 10.0)),
    (LEFT, (0.0, 10.0), (0.0, 0.0)),
    (FIRST, (10.0, 10.0), (10.0, 0.0)),
    (SECOND, (20.0, 0.0), (20.0, 10.0)),
    (BESIDE[0], (50.0, 0.0), (60.0, 0.0)),
    (BESIDE[1], (60.0, 0.0), (60.0, 10.0)),
    (BESIDE[2], (60.0, 10.0), (50.0, 10.0)),
    (BESIDE[3], (50.0, 10.0), (50.0, 0.0)),
];

/// The ring of the middle cell. It also names the outer side of the first one.
const RING: [Member; 6] = [
    (BOTTOM, [2, 3]),
    (SECOND, [1, 1]),
    (LOST, [1, 1]),
    (TOP, [2, 3]),
    (FIRST, [1, 1]),
    (LEFT, [1, 1]),
];

fn members(entries: &[Member]) -> serde_json::Value {
    let members = entries
        .iter()
        .map(|(id, [piece, pieces])| {
            json!({
                "kind": 3, "kind_offset": 0, "curve_primary_id": id, "curve_primary_id_offset": 4,
                "incidence_words": [0, 0, 0, 0, piece, pieces, 0, 0], "incidence_words_offset": 8,
            })
        })
        .collect::<Vec<_>>();
    json!({
        "region_ordinal": 0, "hole": false, "member_count_offset": 340, "members": members,
    })
}

struct Case {
    ring: Vec<Member>,
    parts: Vec<Vec<Member>>,
    has_lost_curve: bool,
    is_placed: bool,
}

impl Default for Case {
    fn default() -> Self {
        Self {
            ring: RING.to_vec(),
            parts: Vec::new(),
            has_lost_curve: true,
            is_placed: false,
        }
    }
}

/// The first cell lies over air. The Cut takes the middle one down to the
/// Sketch, and leaves the last one and the square.
fn bind(case: &Case) -> (ProfileRef, Vec<cadmpeg_ir::report::loss::LossNote>) {
    let shapes = SEGMENTS.map(|(id, start, end)| (id, line(start, end)));
    let parts = case
        .parts
        .iter()
        .map(
            |part| json!({"region_ordinal": 0, "loop_count_offset": 500, "loops": [members(part)]}),
        )
        .collect::<Vec<_>>();
    let scope = typed_part_scope(&[members(&case.ring)], &parts);
    let block = |slot, x, top| Block {
        slot,
        x,
        y: [0.0, 10.0],
        bottom: -1.0,
        tops: [top, top],
    };
    let beside = block(14, [50.0, 60.0], 2.0);
    let mut state = linked_state(2, Some(1));
    state.1 = Some(body(&[
        block(11, [10.0, 20.0], 0.0),
        block(12, [20.0, 30.0], 2.0),
        beside,
    ]));
    let mut previous = linked_state(1, None);
    previous.1 = Some(body(&[block(10, [10.0, 30.0], 2.0), beside]));
    let (profile, _, losses) = bind_changed_region(
        &ProfileGeometryWork::new(),
        &shapes,
        &[BOTTOM, RIGHT, TOP, LEFT],
        vec![state, previous],
        &scope,
        1.0e-7,
        |extrusion| {
            extrusion.travel.operation = DesignExtrudeOperation::Cut;
            extrusion.travel.sides = TravelSides::One(TravelEnd::ThroughAll);
            extrusion.absent_curves = case.has_lost_curve.then(|| AbsentProfileCurves {
                identities: BTreeSet::from([LOST]),
                tracked: Vec::new(),
            });
            extrusion.profile_places = case.is_placed.then(super::placed_profile::moved);
        },
    );
    (profile, losses)
}

fn holds(losses: &[cadmpeg_ir::report::loss::LossNote], code: F3dLossCode) -> bool {
    losses.iter().any(|loss| loss.code == code.kind())
}

#[test]
fn the_changed_region_is_the_profile_when_the_ring_lost_a_curve() {
    let (profile, losses) = bind(&Case::default());
    let ProfileRef::Planar(PlanarProfileRef::SketchRegions { regions, .. }) = &profile else {
        panic!("regions: {profile:?} {losses:?}");
    };
    let [region] = regions.as_slice() else {
        panic!("one region: {regions:?}");
    };
    let sketch = neutral_sketch_id(&placement());
    let outline = region
        .trimmed_uses()
        .map(|use_| use_.entity.as_str().to_owned())
        .collect::<BTreeSet<_>>();
    assert_eq!(
        outline,
        [BOTTOM, SECOND, TOP, FIRST]
            .map(|id| neutral_sketch_curve_id(&sketch, id, 0).as_str().to_owned())
            .into()
    );
    for (code, held) in [
        (F3dLossCode::FeatureProfileTransitionRegionAssumed, true),
        (F3dLossCode::FeatureProfileRegionIdentitiesStale, false),
        (F3dLossCode::FeatureProfileRegionUnresolved, false),
    ] {
        assert_eq!(holds(&losses, code), held, "{losses:?}");
    }
}

/// The Sketch holds every curve, it lies in another component, the ring names a
/// side of the square, or the ring of a further part closes around the square.
#[test]
fn rings_that_can_be_compared_or_pick_a_left_part_keep_the_pick() {
    let mut with_side = RING.to_vec();
    with_side.push((BESIDE[0], [1, 1]));
    let cases = [
        Case {
            has_lost_curve: false,
            ..Case::default()
        },
        Case {
            is_placed: true,
            ..Case::default()
        },
        Case {
            ring: with_side,
            ..Case::default()
        },
        Case {
            parts: vec![RING.to_vec(), BESIDE.map(|id| (id, [1, 1])).to_vec()],
            ..Case::default()
        },
    ];
    for (index, case) in cases.iter().enumerate() {
        let (profile, losses) = bind(case);
        assert!(
            !matches!(
                profile,
                ProfileRef::Planar(PlanarProfileRef::SketchRegions { .. })
            ),
            "case {index}: {profile:?}"
        );
        assert!(
            holds(&losses, F3dLossCode::FeatureProfileRegionUnresolved),
            "case {index}: {losses:?}"
        );
    }
}
