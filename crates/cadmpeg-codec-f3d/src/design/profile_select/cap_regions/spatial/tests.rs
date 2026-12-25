// SPDX-License-Identifier: Apache-2.0

use crate::design::sketches::{
    SpatialSketch, SpatialSketchEntity, SpatialSketchEntityUse, SpatialSketchGeometry,
    SpatialSketchProfile,
};
use cadmpeg_ir::design::ids::SpatialSketchId;
use cadmpeg_ir::math::{Point3, Vector3};

use super::{profiles_agree, profiles_lie_apart};
use crate::history_records::{AsmHistoricalTopology, AsmHistory};
use crate::ids::neutral_spatial_sketch_curve_id;

use crate::test_support::history::{history_of_topologies, plane_faces, PlaneFace};

const TOLERANCE: f64 = 1e-6;

/// Two squares on the XY plane: profile 0 spans 0..10 and profile 1 spans
/// 20..30 along x.
fn two_squares() -> (SpatialSketch, Vec<SpatialSketchEntity>) {
    square_and([20.0, 0.0, 0.0], 10.0)
}

/// Two squares parallel to the XY plane: profile 0 spans 0..10 on it, and
/// profile 1 has the side `size` and its low corner at `low`.
fn square_and(low: [f64; 3], size: f64) -> (SpatialSketch, Vec<SpatialSketchEntity>) {
    let id = SpatialSketchId::mint("f3d:model:spatial-sketch#squares").unwrap();
    let mut entities = Vec::new();
    let mut profiles = Vec::new();
    for (square, [x, y, z], size) in [(0_u64, [0.0; 3], 10.0), (1, low, size)] {
        let corners = [(x, y), (x + size, y), (x + size, y + size), (x, y + size)];
        let mut uses = Vec::new();
        for k in 0..4 {
            let primary = square * 10 + k + 1;
            let start = corners[usize::try_from(k).unwrap()];
            let end = corners[usize::try_from((k + 1) % 4).unwrap()];
            let entity = neutral_spatial_sketch_curve_id(&id, primary, 0);
            // The last side is stored backwards and used reversed.
            let (stored_start, stored_end, reversed) = if k == 3 {
                (end, start, true)
            } else {
                (start, end, false)
            };
            entities.push(SpatialSketchEntity::new(
                entity.clone(),
                id.clone(),
                SpatialSketchGeometry::line(
                    Point3::new(stored_start.0, stored_start.1, z),
                    Point3::new(stored_end.0, stored_end.1, z),
                )
                .unwrap(),
            ));
            uses.push(SpatialSketchEntityUse { entity, reversed });
        }
        profiles.push(
            SpatialSketchProfile::new(
                Point3::new(x, y, z),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                uses,
            )
            .unwrap(),
        );
    }
    (
        SpatialSketch {
            id,
            name: None,
            visible: None,
            native_ref: None,
            profiles,
        },
        entities,
    )
}

fn square(x: f64) -> Vec<(f64, f64)> {
    vec![(x, 0.0), (x + 10.0, 0.0), (x + 10.0, 10.0), (x, 10.0)]
}

/// A history whose state 1 follows the empty state 0 and holds `faces`.
fn extrusion(faces: &[PlaneFace]) -> AsmHistory {
    history_of_topologies(
        "synthetic:test",
        "synthetic:test:history",
        [AsmHistoricalTopology::default(), plane_faces(faces)],
    )
}

#[test]
fn far_caps_that_trace_the_selected_profiles_certify_them() {
    let (sketch, entities) = two_squares();
    let history = extrusion(&[(1, 0.0, vec![square(0.0)]), (2, 3.0, vec![square(0.0)])]);
    let agree = |selected: &[u32]| {
        profiles_agree(
            &sketch,
            &entities,
            selected,
            std::slice::from_ref(&history),
            (1, 0),
            TOLERANCE,
        )
    };
    assert!(agree(&[0]));
    // Every profile is more than the far cap holds.
    assert!(!agree(&[0, 1]));
    assert!(!agree(&[1]));
}

#[test]
fn far_caps_of_both_profiles_certify_both_and_neither_alone() {
    let (sketch, entities) = two_squares();
    let history = extrusion(&[(1, -4.0, vec![square(0.0)]), (2, -4.0, vec![square(20.0)])]);
    let agree = |selected: &[u32]| {
        profiles_agree(
            &sketch,
            &entities,
            selected,
            std::slice::from_ref(&history),
            (1, 0),
            TOLERANCE,
        )
    };
    assert!(agree(&[0, 1]));
    assert!(!agree(&[0]));
    assert!(!agree(&[1]));
}

#[test]
fn caps_on_the_profile_plane_alone_certify_nothing() {
    let (sketch, entities) = two_squares();
    let history = extrusion(&[(1, 0.0, vec![square(0.0)])]);
    assert!(!profiles_agree(
        &sketch,
        &entities,
        &[0],
        std::slice::from_ref(&history),
        (1, 0),
        TOLERANCE,
    ));
}

#[test]
fn a_far_cap_with_a_hole_does_not_certify_the_filled_profile() {
    let (sketch, entities) = two_squares();
    let hole = vec![(2.0, 2.0), (2.0, 4.0), (4.0, 4.0), (4.0, 2.0)];
    let history = extrusion(&[(2, 3.0, vec![square(0.0), hole])]);
    assert!(!profiles_agree(
        &sketch,
        &entities,
        &[0],
        std::slice::from_ref(&history),
        (1, 0),
        TOLERANCE,
    ));
}

#[test]
fn a_transition_from_another_state_certifies_nothing() {
    let (sketch, entities) = two_squares();
    let history = extrusion(&[(2, 3.0, vec![square(0.0)])]);
    assert!(!profiles_agree(
        &sketch,
        &entities,
        &[0],
        std::slice::from_ref(&history),
        (1, 7),
        TOLERANCE,
    ));
}

#[test]
fn profiles_lie_apart_when_their_loops_do_not_meet_on_one_plane() {
    for (name, low, size, apart) in [
        ("beside", [20.0, 0.0, 0.0], 10.0, true),
        ("across a corner", [10.5, 10.5, 0.0], 10.0, true),
        ("at a side", [10.0, 0.0, 0.0], 10.0, false),
        ("at a corner", [10.0, 10.0, 0.0], 10.0, false),
        ("over a side", [5.0, 2.0, 0.0], 10.0, false),
        ("inside", [2.0, 2.0, 0.0], 4.0, false),
        ("around", [-2.0, -2.0, 0.0], 20.0, false),
        ("on another plane", [20.0, 0.0, 5.0], 10.0, false),
    ] {
        let (sketch, entities) = square_and(low, size);
        for selected in [[0, 1], [1, 0]] {
            assert_eq!(
                profiles_lie_apart(&sketch, &entities, &selected, TOLERANCE),
                apart,
                "{name} {selected:?}"
            );
        }
    }
}
