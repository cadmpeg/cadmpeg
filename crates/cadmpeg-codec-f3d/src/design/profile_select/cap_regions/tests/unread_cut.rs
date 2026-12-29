// SPDX-License-Identifier: Apache-2.0
//! Cuts that change a face with an outline that is not read.

use super::*;
use crate::design::profile_select::cap_regions::removed_regions;
use crate::design::profile_select::ScopedExtrudeProfileResolution;
use crate::design::sketches::SketchEntityUse;
use crate::loss::F3dLossCode;

type Ring = Vec<(f64, f64)>;

const LOWER: f64 = -5.0;
const RAISED: f64 = 3.0;

fn rectangle(low: (f64, f64), high: (f64, f64)) -> Ring {
    vec![low, (high.0, low.1), high, (low.0, high.1)]
}

fn plate() -> Ring {
    rectangle((-20.0, -20.0), (20.0, 20.0))
}

fn outline() -> Ring {
    rectangle((0.0, 0.0), (12.0, 10.0))
}

/// Inside `outline`, with one side on its upper side.
fn notch() -> Ring {
    rectangle((4.0, 4.0), (8.0, 10.0))
}

/// Inside `outline`, clear of its sides.
fn island() -> Ring {
    rectangle((4.0, 4.0), (8.0, 7.0))
}

/// Apart from `outline`, on the plate.
fn aside() -> Ring {
    rectangle((14.0, 0.0), (18.0, 4.0))
}

type Face = (f64, Vec<Ring>);

/// The faces of a state. A face apart from the plate stays on each `unread` plane
/// through the step. One of its edges has no carrier, so the plane is not read.
fn state(unread: &[f64], first: i64, faces: &[Face]) -> AsmHistoricalTopology {
    let apart = rectangle((40.0, 40.0), (44.0, 44.0));
    let rows = unread
        .iter()
        .map(|height| (*height, vec![apart.clone()]))
        .chain(faces.iter().cloned())
        .zip(first..)
        .map(|((height, loops), face)| (face, height, loops))
        .collect::<Vec<_>>();
    let mut topology = plane_faces(&rows);
    for face in (0..unread.len()).rev() {
        topology.curve_axes.remove(4 * face + 1);
    }
    topology
}

/// How many regions a cut states, and whether it charges the unread face. The
/// profile picks `outline`, and the Sketch also holds the curves of `inner`.
fn cut(
    scope: RemovedScope,
    inner: &[Ring],
    unread: &[f64],
    [before, after]: [&[Face]; 2],
) -> Option<(usize, bool)> {
    let mut sketch = xy_sketch();
    let mut entities = polygon("outline", &outline());
    sketch.profiles = vec![entities
        .iter()
        .map(|entity| SketchEntityUse {
            entity: entity.id().clone(),
            reversed: false,
        })
        .collect()];
    for (index, ring) in inner.iter().enumerate() {
        entities.extend(polygon(&format!("inner-{index}"), ring));
    }
    let history = cut_history(state(unread, 1, before), state(unread, 11, after));
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let work = ProfileGeometryWork::new();
    let resolution = ScopedExtrudeProfileResolution {
        entities: &entities,
        spatial_entities: &[],
        histories: std::slice::from_ref(&history),
        linear_tolerance: TOLERANCE,
        angular_tolerance: 1e-9,
        profile_work: &work,
        ctx: &ctx,
    };
    let selection = removed_regions(
        &sketch,
        resolution,
        (2, 1),
        Some(&ResolvedProfileSelection::Loops(vec![0])),
        scope,
    )
    .unwrap()?;
    let ResolvedProfileSelection::Regions(regions) = selection else {
        panic!("a cut states regions");
    };
    work.finish_selection();
    let code = F3dLossCode::FeatureProfileCutFaceUnread.kind();
    let is_charged = work.losses().iter().any(|loss| loss.code == code);
    Some((regions.len(), is_charged))
}

#[test]
fn an_older_pocket_beside_the_removed_region_stays_out_of_the_profile() {
    let before = vec![plate(), notch()];
    let after = vec![plate(), outline()];
    let stated = cut(
        RemovedScope::BeyondProfile,
        &[notch()],
        &[0.0],
        [
            &[(0.0, before.clone()), (LOWER, before)],
            &[(0.0, after.clone()), (LOWER, after)],
        ],
    );
    assert_eq!(stated, Some((1, true)));
}

#[test]
fn an_unread_face_that_loses_material_beside_the_regions_refuses_them() {
    let after = vec![plate(), outline()];
    let stated = cut(
        RemovedScope::BeyondProfile,
        &[notch()],
        &[0.0],
        [
            &[(0.0, vec![plate()]), (LOWER, vec![plate(), notch()])],
            &[(0.0, after.clone()), (LOWER, after)],
        ],
    );
    assert_eq!(stated, None);
}

#[test]
fn an_unread_plane_that_loses_a_face_beside_the_regions_refuses_them() {
    let stated = cut(
        RemovedScope::BeyondProfile,
        &[notch()],
        &[RAISED],
        [
            &[(RAISED, vec![notch()]), (LOWER, vec![plate(), notch()])],
            &[(LOWER, vec![plate(), outline()])],
        ],
    );
    assert_eq!(stated, None);
}

#[test]
fn an_unread_plane_that_loses_a_face_inside_the_regions_refuses_them() {
    let stated = cut(
        RemovedScope::StoredProfile,
        &[island()],
        &[RAISED],
        [
            &[(RAISED, vec![island()]), (LOWER, vec![plate(), island()])],
            &[(LOWER, vec![plate(), outline()])],
        ],
    );
    assert_eq!(stated, None);
}

/// A region of the Sketch reaches past the side of the plate at u = 20.
#[test]
fn a_region_that_reaches_past_the_removed_material_is_refused() {
    let wide = rectangle((14.0, 0.0), (24.0, 4.0));
    let notched = vec![
        (-20.0, -20.0),
        (20.0, -20.0),
        (20.0, 0.0),
        (14.0, 0.0),
        (14.0, 4.0),
        (20.0, 4.0),
        (20.0, 20.0),
        (-20.0, 20.0),
    ];
    for (region, expected) in [
        (wide, None),
        (rectangle((14.0, 0.0), (20.0, 4.0)), Some((1, true))),
    ] {
        let stated = cut(
            RemovedScope::BeyondProfile,
            &[region],
            &[0.0],
            [
                &[(0.0, vec![plate()]), (LOWER, vec![plate()])],
                &[(0.0, vec![notched.clone()]), (LOWER, vec![notched.clone()])],
            ],
        );
        assert_eq!(stated, expected);
    }
}

/// A drafted cut opens downward to the thin wall around `outline`.
#[test]
fn a_drafted_cut_leaves_the_wall_around_its_profile_out() {
    let wall = rectangle((-1.0, -1.0), (13.0, 11.0));
    let opened = rectangle((-0.9, -0.9), (12.9, 10.9));
    let stated = cut(
        RemovedScope::BeyondProfile,
        std::slice::from_ref(&wall),
        &[0.0],
        [
            &[(0.0, vec![wall.clone()]), (LOWER, vec![wall.clone()])],
            &[
                (0.0, vec![wall.clone(), outline()]),
                (LOWER, vec![wall.clone(), opened]),
            ],
        ],
    );
    assert_eq!(stated, None);
}

#[test]
fn a_full_circle_is_divided_from_every_start() {
    let center = Point2::new(3.0, 2.0);
    for degrees in 0..360 {
        let (sin, cos) = f64::from(degrees).to_radians().sin_cos();
        let start = Point2::new(center.u + cos, center.v + sin);
        let across = Point2::new(center.u - cos, center.v - sin);
        let circle = super::super::full_circle(center, 1.0, start).unwrap();
        let parts = super::super::compact::split_piece(&circle, &[across], TOLERANCE);
        assert_eq!(parts.len(), 2, "{degrees}");
    }
}

/// A cut around the island, which stays. The faces `before` and `after` are beside
/// it, and the loops `open` are open in the read face in both states.
fn cut_around_the_island(
    open: &[Ring],
    unread: &[f64],
    [before, after]: [Vec<Face>; 2],
) -> Option<(usize, bool)> {
    let read = |loops: &[Ring]| (LOWER, [&[plate()][..], loops, open].concat());
    let before = [vec![read(&[])], before].concat();
    let after = [vec![read(&[outline()]), (LOWER, vec![island()])], after].concat();
    cut(
        RemovedScope::StoredProfile,
        &[island(), aside()],
        unread,
        [&before, &after],
    )
}

#[test]
fn a_cut_around_an_island_leaves_it_out_of_the_profile() {
    let before = vec![(0.0, vec![plate()])];
    let after = vec![(0.0, vec![plate(), outline()]), (0.0, vec![island()])];
    assert_eq!(
        cut_around_the_island(&[], &[0.0], [before, after]),
        Some((1, true))
    );
}

/// The cut leaves the island on one read plane, and removes it on another one or
/// leaves it there too.
#[test]
fn an_island_that_one_read_plane_loses_refuses_the_stored_profile() {
    let deep = 2.0 * LOWER;
    for (kept, expected) in [(false, None), (true, Some((1, true)))] {
        let before = vec![(0.0, vec![plate()]), (deep, vec![plate()])];
        let mut after = vec![
            (0.0, vec![plate(), outline()]),
            (0.0, vec![island()]),
            (deep, vec![plate(), outline()]),
        ];
        after.extend(kept.then(|| (deep, vec![island()])));
        let stated = cut_around_the_island(&[], &[0.0], [before, after]);
        assert_eq!(stated, expected, "{kept}");
    }
}

#[test]
fn a_removed_region_that_other_curves_bound_refuses_the_stored_profile() {
    let cut_out = vec![plate(), aside(), outline()];
    let before = [(0.0, vec![plate(), aside()]), (LOWER, vec![plate()])];
    let after = [
        (0.0, cut_out.clone()),
        (0.0, vec![island()]),
        (LOWER, cut_out),
        (LOWER, vec![island()]),
    ];
    let stated = cut(
        RemovedScope::StoredProfile,
        &[island(), aside()],
        &[0.0],
        [&before, &after],
    );
    assert_eq!(stated, None);
}

#[test]
fn a_lost_edge_that_leaves_the_regions_between_its_ends_refuses_them() {
    let across = vec![(2.0, 2.0), (16.0, 5.0), (2.0, 8.0)];
    let before = vec![(RAISED, vec![across])];
    assert_eq!(
        cut_around_the_island(&[], &[RAISED], [before, Vec::new()]),
        None
    );
}

#[test]
fn an_edge_on_another_unread_plane_does_not_keep_a_lost_face() {
    let before = vec![(0.0, vec![plate()]), (RAISED, vec![aside()])];
    let after = vec![
        (0.0, vec![plate(), aside(), outline()]),
        (0.0, vec![island()]),
    ];
    assert_eq!(
        cut_around_the_island(&[aside()], &[0.0, RAISED], [before, after]),
        None
    );
}

#[test]
fn a_lost_face_in_a_hole_of_its_neighbor_refuses_the_regions() {
    let before = vec![(0.0, vec![plate(), aside()]), (0.0, vec![aside()])];
    let after = vec![
        (0.0, vec![plate(), aside(), outline()]),
        (0.0, vec![island()]),
    ];
    assert_eq!(
        cut_around_the_island(&[aside()], &[0.0], [before, after]),
        None
    );
}
