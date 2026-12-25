// SPDX-License-Identifier: Apache-2.0
//! Stored rings with members of kind 0 that state no region, and the caps of
//! the transition.

use super::*;
use crate::design::extrude_travel::TravelSides;
use crate::design::profile_select::cap_regions::compact::tests::prism_over;
use crate::design::profiles::{PlanarProfileRef, ProfileRef};
use crate::loss::F3dLossCode;
use cadmpeg_core::json;
use cadmpeg_f3d_native::records::feature::scope::DesignParameterScope;

type SketchPoint = (f64, f64);

const MOVED: u64 = 118;

const SEGMENTS: [(u64, SketchPoint, SketchPoint); 6] = [
    (103, (0.0, 0.0), (4.0, 0.0)),
    (106, (4.0, 0.0), (4.0, 1.0)),
    (109, (4.0, 1.0), (0.0, 1.0)),
    (112, (0.0, 1.0), (0.0, 0.0)),
    (115, (2.0, 0.0), (2.0, 1.0)),
    (MOVED, (6.0, 0.0), (6.0, 1.0)),
];

fn scope(kind: u32) -> DesignParameterScope {
    let members = [103, 115, 109, 112, MOVED].map(|id| {
        json!({
            "kind": kind, "kind_offset": 0, "curve_primary_id": id, "curve_primary_id_offset": 4,
            "incidence_words": [0, 0, 0, 0, 1, 1, 0, 0], "incidence_words_offset": 8,
        })
    });
    typed_region_scope(&[json!({
        "region_ordinal": 0, "hole": false, "member_count_offset": 340,
        "members": members.to_vec(),
    })])
}

fn bind(kind: u32) -> (ProfileRef, bool, Vec<cadmpeg_ir::report::loss::LossNote>) {
    let shapes = SEGMENTS.map(|(id, start, end)| {
        (
            id,
            SketchGeometry::line(Point2::new(start.0, start.1), Point2::new(end.0, end.1)).unwrap(),
        )
    });
    let mut after = crate::test_support::history::linked_state(2, Some(1));
    after.1 = Some(prism_over(2.0));
    bind_typed_region(
        &shapes,
        &[103, 106, 109, 112],
        vec![after, crate::test_support::history::linked_state(1, None)],
        &scope(kind),
        Some(TravelSides::One(crate::test_support::extrusion::distance(
            2.0,
        ))),
        1.0e-6,
    )
}

#[test]
fn the_caps_of_the_transition_state_the_profile_of_open_rings_of_kind_zero() {
    let (profile, inferred, losses) = bind(0);
    let ProfileRef::Planar(PlanarProfileRef::SketchRegions { regions, .. }) = &profile else {
        panic!("regions: {profile:?} {losses:?}");
    };
    let [SketchProfileRegion::Trimmed {
        outer_boundary,
        hole_boundaries,
    }] = regions.as_slice()
    else {
        panic!("one region: {regions:?}");
    };
    assert!(hole_boundaries.is_empty());
    let sketch = neutral_sketch_id(&placement());
    let around = outer_boundary
        .iter()
        .map(|use_| use_.entity.clone())
        .collect::<HashSet<_>>();
    let left = [103, 115, 109, 112].map(|id| neutral_sketch_curve_id(&sketch, id, 0));
    assert_eq!(around, HashSet::from(left));
    assert!(inferred);
    let [loss] = losses.as_slice() else {
        panic!("one loss: {losses:?}")
    };
    assert_eq!(
        loss.code,
        F3dLossCode::FeatureProfileTransitionRegionAssumed.kind()
    );
}

#[test]
fn open_rings_of_the_other_kinds_stay_native() {
    for kind in [2, 3] {
        let (profile, _, losses) = bind(kind);
        assert!(matches!(
            profile,
            ProfileRef::Planar(PlanarProfileRef::SketchSelection { .. })
        ));
        let [loss] = losses.as_slice() else {
            panic!("one loss: {losses:?}")
        };
        assert_eq!(
            loss.code,
            F3dLossCode::FeatureProfileRegionUnresolved.kind()
        );
    }
}
