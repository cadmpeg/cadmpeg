// SPDX-License-Identifier: Apache-2.0
//! Stored rings of an Extrude whose later state has a cap on the same area.

use super::*;
use crate::design::profile_select::tests::after_state_picks::rectangle_cap;
use crate::design::profiles::{PlanarProfileRef, ProfileRef};
use crate::loss::F3dLossCode;
use cadmpeg_core::json;
use cadmpeg_f3d_native::history_records::AsmHistoricalTopology;
use cadmpeg_f3d_native::records::feature::scope::DesignParameterScope;
use cadmpeg_ir::report::loss::LossNote;

pub(super) type SketchPoint = (f64, f64);

pub(super) const SEGMENTS: [(u64, SketchPoint, SketchPoint); 6] = [
    (103, (0.0, 0.0), (4.0, 0.0)),
    (106, (4.0, 0.0), (4.0, 3.0)),
    (109, (4.0, 3.0), (0.0, 3.0)),
    (112, (0.0, 3.0), (0.0, 0.0)),
    (115, (2.0, 0.0), (2.0, 3.0)),
    (118, (0.0, 1.5), (2.0, 1.5)),
];

pub(super) type Member = (u64, u32, [u32; 2]);

const LEFT_PART: [Member; 4] = [
    (103, 0, [1, 2]),
    (115, 0, [1, 1]),
    (109, 0, [2, 2]),
    (112, 0, [1, 1]),
];

fn scope(ring: &[Member]) -> DesignParameterScope {
    let members = ring
        .iter()
        .map(|&(id, reversed, [piece, pieces])| {
            json!({
                "kind": 3, "kind_offset": 0, "curve_primary_id": id, "curve_primary_id_offset": 4,
                "incidence_words": [0, 0, 0, reversed, piece, pieces, 0, 0],
                "incidence_words_offset": 8,
            })
        })
        .collect::<Vec<_>>();
    typed_region_scope(&[0, 1].map(|region| {
        json!({
            "region_ordinal": region, "hole": false, "member_count_offset": 340,
            "members": members.clone(),
        })
    }))
}

pub(super) struct Bound {
    pub(super) profile: ProfileRef,
    pub(super) inferred: bool,
    pub(super) losses: Vec<LossNote>,
}

pub(super) fn bind(
    shapes: &[(u64, SketchGeometry)],
    profile: &[u64],
    ring: &[Member],
    cap: bool,
) -> Bound {
    let mut topology = AsmHistoricalTopology::default();
    if cap {
        rectangle_cap(&mut topology, 100, 0.0, 2.0);
    }
    let mut state = crate::test_support::history::linked_state(2, None);
    state.1 = Some(topology);
    let (profile, inferred, losses) =
        bind_typed_region(shapes, profile, vec![state], &scope(ring), None, 1.0e-7);
    Bound {
        profile,
        inferred,
        losses,
    }
}

pub(super) fn line(start: SketchPoint, end: SketchPoint) -> SketchGeometry {
    SketchGeometry::line(Point2::new(start.0, start.1), Point2::new(end.0, end.1)).unwrap()
}

#[test]
fn a_closed_ring_comes_before_the_cap_of_the_state_after_it() {
    let shapes = SEGMENTS.map(|(id, start, end)| (id, line(start, end)));
    let bound = bind(&shapes, &[103, 106, 109, 112], &LEFT_PART, true);
    let ProfileRef::Planar(PlanarProfileRef::SketchRegions { regions, .. }) = &bound.profile else {
        panic!("regions: {:?} {:?}", bound.profile, bound.losses);
    };
    assert!(matches!(
        regions.as_slice(),
        [SketchProfileRegion::Trimmed { .. }]
    ));
    assert!(bound.losses.is_empty(), "{:?}", bound.losses);
}

#[test]
fn a_ring_against_the_flag_of_a_line_comes_after_the_cap_with_a_loss() {
    let shapes = SEGMENTS.map(|(id, start, end)| (id, line(start, end)));
    let mut ring = LEFT_PART;
    ring[1].1 = 1;
    let direction = F3dLossCode::FeatureProfileLineDirectionAssumed.kind();
    let bound = bind(&shapes, &[103, 106, 109, 112], &ring, false);
    let ProfileRef::Planar(PlanarProfileRef::SketchRegions { regions, .. }) = &bound.profile else {
        panic!("regions: {:?} {:?}", bound.profile, bound.losses);
    };
    assert_eq!(regions.len(), 1);
    assert!(bound.inferred);
    let codes = bound
        .losses
        .iter()
        .map(|loss| loss.code.clone())
        .collect::<Vec<_>>();
    assert_eq!(codes, std::slice::from_ref(&direction));

    let bound = bind(&shapes, &[103, 106, 109, 112], &ring, true);
    assert!(bound
        .losses
        .iter()
        .any(|loss| loss.code == F3dLossCode::FeatureProfileAfterStateCapAssumed.kind()));
    assert!(bound.losses.iter().all(|loss| loss.code != direction));
}

/// The ring also names a line that was moved away after the pick.
#[test]
fn a_ring_with_a_changed_curve_is_read_with_a_loss() {
    let mut shapes = SEGMENTS
        .map(|(id, start, end)| (id, line(start, end)))
        .to_vec();
    shapes.push((121, line((0.0, -5.0), (4.0, -5.0))));
    let direction = F3dLossCode::FeatureProfileLineDirectionAssumed;
    let changed = F3dLossCode::FeatureProfileChangedCurveAssumed;
    for (reversed, expected) in [
        (0, vec![changed.kind()]),
        (1, vec![direction.kind(), changed.kind()]),
    ] {
        let mut ring = LEFT_PART.to_vec();
        ring[1].1 = reversed;
        ring.push((121, 0, [1, 3]));
        let bound = bind(&shapes, &[103, 106, 109, 112], &ring, false);
        let ProfileRef::Planar(PlanarProfileRef::SketchRegions { regions, .. }) = &bound.profile
        else {
            panic!("regions: {:?} {:?}", bound.profile, bound.losses);
        };
        assert_eq!(regions.len(), 1);
        assert!(bound.inferred);
        let codes = bound
            .losses
            .iter()
            .map(|loss| loss.code.clone())
            .collect::<Vec<_>>();
        assert_eq!(codes, expected);
    }
}
