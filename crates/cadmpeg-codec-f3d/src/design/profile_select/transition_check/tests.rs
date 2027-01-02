// SPDX-License-Identifier: Apache-2.0

use super::{compare, lies_on, shows_part_of, Checked, ShownBy, Stored, StoredRegion};
use crate::design::geometry::ProfileGeometryWork;
use crate::design::profile_select::{ExtrudeProfileResolution, ScopedExtrudeProfileResolution};
use crate::design::profiles::{PlanarProfileRef, SketchProfileRegion};
use crate::design::scope_histories::ScopeHistories;
use crate::design::sketches::{Sketch, SketchEntity, SketchEntityUse, SketchGeometry};
use cadmpeg_core::CodecError;
use cadmpeg_f3d_native::history_records::fast_map::{FastMap, FastSet};
use cadmpeg_ir::design::ids::{SketchEntityId, SketchId};
use cadmpeg_ir::design::ops::sketch::PlanarCurve;
use cadmpeg_ir::design::regions::TrimmedBoundaryUse;
use cadmpeg_ir::geometry::pcurve::PcurveNurbs;
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::scalar::DirectedParameterRange;
use cadmpeg_ir::scalar::Length;

const LINEAR_TOLERANCE: f64 = 1.0e-7;
const ANGULAR_TOLERANCE: f64 = 1.0e-9;

const CIRCLES: [((f64, f64), f64); 9] = [
    ((0.0, 3.5), 1.0),
    ((20.0, 0.0), 2.0),
    ((30.0, 0.0), 2.0),
    ((0.0, 0.0), 5.0),
    ((0.0, 3.5), 1.2),
    ((0.0, 3.5), 0.5),
    ((0.0, -2.0), 1.0),
    ((1.0, -2.0), 1.0),
    ((0.25, -2.0), 2.0),
];
const LOOPS: usize = 4;

fn circle(index: usize) -> SketchEntityId {
    SketchEntityId::mint(format!("f3d:model:sketch-entity#{index}")).unwrap()
}

fn region(outer: usize, holes: &[usize]) -> SketchProfileRegion {
    let ring = |index| {
        vec![TrimmedBoundaryUse {
            entity: circle(index),
            parameter_range: DirectedParameterRange::new([0.0, std::f64::consts::TAU]).unwrap(),
            reversed: false,
        }]
    };
    SketchProfileRegion::trimmed(ring(outer), holes.iter().copied().map(ring).collect()).unwrap()
}

fn disc(index: usize) -> SketchProfileRegion {
    region(index, &[])
}

fn sketch_id() -> SketchId {
    SketchId::mint("f3d:model:sketch#circles").unwrap()
}

fn loops(indices: &[u32]) -> PlanarProfileRef {
    PlanarProfileRef::sketch_profiles(sketch_id(), indices.to_vec()).unwrap()
}

fn stored(outline: &[usize], named: &[usize], closed: &[usize], complete: bool) -> Stored {
    Stored {
        outline: outline.iter().copied().map(circle).collect(),
        named: named.iter().copied().map(circle).collect(),
        holes: FastSet::default(),
        exteriors: outline
            .iter()
            .map(|index| [circle(*index)].into_iter().collect())
            .collect(),
        first_exteriors: Vec::new(),
        picked_holes: Vec::new(),
        hole_lost: Vec::new(),
        sides: FastMap::default(),
        hole_sides: FastMap::default(),
        exterior_sides: FastMap::default(),
        bare_holes: FastMap::default(),
        closed: closed.iter().copied().map(disc).collect(),
        assumed: Vec::new(),
        complete,
        absent: false,
        coincident: Vec::new(),
        open: false,
    }
}

fn check(shown: &PlanarProfileRef, stored: Stored) -> Checked {
    with_circles(|sketch, resolution| compare((shown, ShownBy::Faces), stored, sketch, resolution))
}

fn with_circles<T>(
    read: impl FnOnce(&Sketch, ScopedExtrudeProfileResolution<'_>) -> Result<T, CodecError>,
) -> T {
    let entities = CIRCLES
        .iter()
        .enumerate()
        .map(|(index, ((u, v), radius))| {
            SketchEntity::new(
                circle(index),
                sketch_id(),
                SketchGeometry::circle(Point2::new(*u, *v), Length::new(*radius).unwrap()).unwrap(),
            )
        })
        .collect::<Vec<_>>();
    let profiles = (0..LOOPS)
        .map(|index| {
            vec![SketchEntityUse {
                entity: circle(index),
                reversed: false,
            }]
        })
        .collect();
    with_curves(&entities, profiles, read)
}

fn with_curves<T>(
    entities: &[SketchEntity],
    profiles: Vec<Vec<SketchEntityUse>>,
    read: impl FnOnce(&Sketch, ScopedExtrudeProfileResolution<'_>) -> Result<T, CodecError>,
) -> T {
    let sketch = Sketch {
        id: sketch_id(),
        name: None,
        visible: None,
        frame: crate::design::test_support::sketch_frame(),
        origin: None,
        profiles,
        native_ref: None,
    };
    let work = ProfileGeometryWork::new();
    let scope_histories = ScopeHistories::default();
    crate::test_support::with_decode_context(|ctx| {
        let resolution = ExtrudeProfileResolution {
            entities,
            spatial_sketches: &[],
            spatial_entities: &[],
            histories: &[],
            scope_histories: &scope_histories,
            linear_tolerance: LINEAR_TOLERANCE,
            angular_tolerance: ANGULAR_TOLERANCE,
            profile_work: &work,
            ctx,
        }
        .scoped(&[]);
        read(&sketch, resolution)
    })
    .unwrap()
}

fn region_count(profile: &PlanarProfileRef) -> usize {
    match profile {
        PlanarProfileRef::SketchRegions { regions, .. } => regions.as_slice().len(),
        PlanarProfileRef::SketchProfiles { profiles, .. } => profiles.as_slice().len(),
        _ => panic!("regions of the Sketch"),
    }
}

#[test]
fn regions_that_equal_the_closed_rings_agree() {
    let shown = [1, 2].map(|index| SketchProfileRegion::loops(index, Vec::new()).unwrap());
    let shown = PlanarProfileRef::sketch_regions(sketch_id(), shown.to_vec()).unwrap();
    let whole = stored(&[1, 2], &[1, 2], &[1, 2], true);
    assert!(matches!(check(&shown, whole), Checked::Agrees));
}

#[test]
fn closed_rings_replace_other_regions() {
    for shown in [&[1][..], &[1, 2, 3]] {
        let whole = stored(&[1, 2], &[1, 2], &[1, 2], true);
        let Checked::Stored(profile) = check(&loops(shown), whole) else {
            panic!("the stored rings: {shown:?}");
        };
        assert_eq!(region_count(&profile), 2);
    }
}

#[test]
fn regions_are_the_same_when_they_cover_the_same_area_at_the_same_place() {
    let discs = |indices: &[usize]| {
        let regions = indices.iter().copied().map(disc).collect();
        PlanarProfileRef::sketch_regions(sketch_id(), regions).unwrap()
    };
    // The circles 1 and 2 have one radius and two centers.
    for (left, right, same) in [
        (&[1, 2][..], &[2, 1][..], true),
        (&[1][..], &[2][..], false),
        (&[1][..], &[1, 2][..], false),
    ] {
        let found = with_circles(|sketch, resolution| {
            super::same_regions(&loops(left), &discs(right), sketch, resolution)
        });
        assert_eq!(found, same, "{left:?} {right:?}");
    }
}

fn ring_with_hole() -> Stored {
    Stored {
        closed: vec![region(3, &[0])],
        holes: [circle(0)].into_iter().collect(),
        exteriors: vec![[circle(3)].into_iter().collect()],
        ..stored(&[3, 0], &[3, 0], &[], true)
    }
}

#[test]
fn a_whole_loop_leaves_out_the_stored_loops_inside_it() {
    for (rings, holes) in [
        (ring_with_hole(), vec![0]),
        (stored(&[3], &[3], &[3], true), Vec::new()),
    ] {
        let Checked::Stored(profile) = check(&loops(&[3]), rings) else {
            panic!("the stored rings");
        };
        let whole = SketchProfileRegion::loops(3, holes).unwrap();
        assert_eq!(
            profile,
            PlanarProfileRef::sketch_regions(sketch_id(), vec![whole]).unwrap()
        );
    }
}

#[test]
fn an_unlisted_loop_is_a_hole_when_a_hole_ring_is_lost() {
    for (absent, hole_lost, holes) in [
        (true, true, vec![0]),
        (true, false, Vec::new()),
        (false, false, Vec::new()),
    ] {
        let rings = || Stored {
            absent,
            hole_lost: hole_lost
                .then(|| [circle(3)].into_iter().collect())
                .into_iter()
                .collect(),
            ..stored(&[3], &[3], &[], false)
        };
        let whole = SketchProfileRegion::loops(3, holes).unwrap();
        let whole = PlanarProfileRef::sketch_regions(sketch_id(), vec![whole]).unwrap();
        for shown in [&[3][..], &[3, 0]] {
            let Checked::Assumed(profile) = check(&loops(shown), rings()) else {
                panic!("an assumption: {shown:?}");
            };
            assert_eq!(profile, whole);
        }
    }
}

#[test]
fn an_unlisted_region_with_its_own_boundary_is_no_lost_hole() {
    let whole = |outer, holes: &[u32]| SketchProfileRegion::loops(outer, holes.to_vec()).unwrap();
    let regions = |regions| PlanarProfileRef::sketch_regions(sketch_id(), regions).unwrap();
    let ring = || region(3, &[0]);
    for (shown, named, expected) in [
        (vec![ring(), disc(0)], false, vec![ring(), disc(0)]),
        (vec![ring(), disc(0)], true, vec![ring()]),
        (vec![ring()], false, vec![ring()]),
        (vec![disc(3), disc(0)], false, vec![disc(3)]),
        (
            vec![whole(3, &[0]), whole(0, &[])],
            false,
            vec![whole(3, &[0]), whole(0, &[])],
        ),
        (
            vec![whole(3, &[]), whole(0, &[])],
            false,
            vec![whole(3, &[0])],
        ),
    ] {
        let rings = Stored {
            absent: true,
            holes: named.then(|| circle(0)).into_iter().collect(),
            hole_lost: vec![[circle(3)].into_iter().collect()],
            ..stored(&[3], &[3], &[], false)
        };
        let Checked::Assumed(profile) = check(&regions(shown), rings) else {
            panic!("an assumption: {expected:?}");
        };
        assert_eq!(profile, regions(expected));
    }
    for (hole, closed, expected) in [(4, 4, disc(4)), (0, 3, disc(0))] {
        let shown = regions(vec![region(3, &[hole]), disc(0)]);
        let rings = Stored {
            absent: true,
            hole_lost: vec![[circle(3)].into_iter().collect()],
            ..stored(&[3], &[3, 4], &[closed], false)
        };
        let Checked::Assumed(profile) = check(&shown, rings) else {
            panic!("an assumption: {expected:?}");
        };
        assert_eq!(profile, regions(vec![region(3, &[hole]), expected]));
    }
    let shown = regions(vec![region(3, &[4]), region(0, &[5]), disc(5)]);
    let rings = Stored {
        absent: true,
        hole_lost: vec![FastSet::default()],
        ..stored(&[4], &[4], &[4], false)
    };
    let Checked::Assumed(profile) = check(&shown, rings) else {
        panic!("an assumption: the closed part");
    };
    assert_eq!(profile, regions(vec![region(3, &[4]), disc(4)]));
}

/// The part of circle 7 outside circle 6 lies in circle 8.
#[test]
fn a_region_that_touches_a_stored_hole_from_outside_can_lie_in_another_part_of_it() {
    let arc = |index, end: f64, reversed| TrimmedBoundaryUse {
        entity: circle(index),
        parameter_range: DirectedParameterRange::new([-end, end]).unwrap(),
        reversed,
    };
    let third = std::f64::consts::FRAC_PI_3;
    let crescent = SketchProfileRegion::trimmed(
        vec![arc(7, 2.0 * third, false), arc(6, third, true)],
        Vec::new(),
    )
    .unwrap();
    let regions = |regions| PlanarProfileRef::sketch_regions(sketch_id(), regions).unwrap();
    let both = || regions(vec![region(3, &[8]), crescent.clone()]);
    for (holes, expected) in [
        (&[6][..], both()),
        (&[6, 8], regions(vec![region(3, &[8])])),
    ] {
        let rings = Stored {
            absent: true,
            holes: holes.iter().copied().map(circle).collect(),
            hole_sides: holes
                .iter()
                .map(|index| (circle(*index), [false, true]))
                .collect(),
            ..stored(&[3], &[3], &[], false)
        };
        let Checked::Assumed(profile) = check(&both(), rings) else {
            panic!("an assumption: {holes:?}");
        };
        assert_eq!(profile, expected);
    }
}

#[test]
fn a_ring_with_a_reversed_curve_is_measured_along_the_ring() {
    let half = |reversed: bool| {
        let use_ = |from: f64, to: f64| TrimmedBoundaryUse {
            entity: circle(3),
            parameter_range: DirectedParameterRange::new([from, to]).unwrap(),
            reversed,
        };
        let quarter = std::f64::consts::FRAC_PI_2;
        let mut ring = (0..4u32)
            .map(|at| use_(quarter * f64::from(at), quarter * f64::from(at + 1)))
            .collect::<Vec<_>>();
        if reversed {
            ring.reverse();
        }
        SketchProfileRegion::trimmed(ring, Vec::new()).unwrap()
    };
    for reversed in [false, true] {
        let shown = PlanarProfileRef::sketch_regions(sketch_id(), vec![half(reversed)]).unwrap();
        assert!(matches!(
            check(&shown, stored(&[3], &[3], &[3], true)),
            Checked::Agrees
        ));
    }
}

#[test]
fn a_closed_part_that_the_transition_does_not_show_is_added() {
    for outline in [&[1][..], &[1, 2]] {
        let rings = stored(outline, &[1, 2], &[2], false);
        let Checked::Assumed(profile) = check(&loops(&[1]), rings) else {
            panic!("an assumption: {outline:?}");
        };
        assert_eq!(region_count(&profile), 2);
    }
}

#[test]
fn an_assumed_part_that_the_profile_does_not_cover_is_refused() {
    for (closed, part, assumed) in [(&[][..], 1, true), (&[], 2, false), (&[2], 2, true)] {
        let rings = Stored {
            assumed: vec![disc(part)],
            ..stored(&[1], &[1, 2], closed, false)
        };
        let checked = check(&loops(&[1]), rings);
        assert_eq!(
            matches!(checked, Checked::Assumed(_)),
            assumed,
            "{closed:?} {part}"
        );
        assert_eq!(
            matches!(checked, Checked::Refused),
            !assumed,
            "{closed:?} {part}"
        );
    }
}

#[test]
fn regions_that_contradict_open_rings_are_refused() {
    let lacking = stored(&[1, 2], &[1, 2], &[], false);
    assert!(matches!(check(&loops(&[1]), lacking), Checked::Refused));
    let added = stored(&[1], &[1], &[], false);
    assert!(matches!(check(&loops(&[1, 2]), added), Checked::Refused));
    let replaced = Stored {
        absent: true,
        ..stored(&[1], &[1], &[], false)
    };
    assert!(matches!(
        check(&loops(&[1, 2]), replaced),
        Checked::Assumed(_)
    ));
}

#[test]
fn regions_on_the_other_side_of_every_stored_curve_are_refused() {
    const FORWARD: [bool; 2] = [true, false];
    const REVERSED: [bool; 2] = [false, true];
    for (sides, assumed) in [
        (vec![(1, FORWARD), (2, FORWARD)], true),
        (vec![(1, REVERSED), (2, FORWARD)], true),
        (vec![(1, REVERSED), (2, REVERSED)], false),
        (vec![(1, REVERSED)], false),
        (vec![(1, [true, true])], true),
        (vec![(3, REVERSED)], true),
    ] {
        let rings = Stored {
            sides: sides
                .iter()
                .map(|(index, sides)| (circle(*index), *sides))
                .collect(),
            ..stored(&[1, 2], &[1, 2], &[], false)
        };
        let checked = check(&loops(&[1, 2]), rings);
        assert_eq!(matches!(checked, Checked::Assumed(_)), assumed, "{sides:?}");
        assert_eq!(matches!(checked, Checked::Refused), !assumed, "{sides:?}");
    }
    let shown = PlanarProfileRef::sketch_regions(sketch_id(), vec![region(3, &[0])]).unwrap();
    for (sides, assumed) in [(REVERSED, true), (FORWARD, false)] {
        let rings = Stored {
            sides: [(circle(0), sides)].into_iter().collect(),
            ..stored(&[3, 0], &[3, 0], &[], false)
        };
        let checked = check(&shown, rings);
        assert_eq!(matches!(checked, Checked::Assumed(_)), assumed, "{sides:?}");
    }
}

/// The curves 0 to 3 run clockwise around a rectangle, and the curves 4 to 7 run
/// along them.
#[test]
fn a_second_curve_along_an_outline_curve_states_its_side_too() {
    const FORWARD: [bool; 2] = [true, false];
    const REVERSED: [bool; 2] = [false, true];
    let corners = [(0.0, 0.0), (2.0, 0.0), (2.0, 1.0), (0.0, 1.0)];
    let line = |index: usize, from: (f64, f64), to: (f64, f64)| {
        let [from, to] = [from, to].map(|(u, v)| Point2::new(u, v));
        SketchEntity::new(
            circle(index),
            sketch_id(),
            SketchGeometry::line(from, to).unwrap(),
        )
    };
    let boundary = (0..4)
        .map(|side| SketchProfileBoundaryUse {
            entity: circle(side),
            parameter_range: DirectedParameterRange::new([0.0, 1.0]).unwrap(),
            reversed: true,
        })
        .collect();
    let rectangle = SketchProfileRegion::trimmed(boundary, Vec::new()).unwrap();
    let shown = PlanarProfileRef::sketch_regions(sketch_id(), vec![rectangle]).unwrap();
    for (against, second, assumed) in [
        (true, Some(FORWARD), true),
        (true, Some(REVERSED), false),
        (false, Some(REVERSED), true),
        (false, Some(FORWARD), false),
        (true, None, false),
    ] {
        let sides = (0..4).map(|side| [corners[side], corners[(side + 1) % 4]]);
        let entities = sides
            .enumerate()
            .flat_map(|(side, [from, to])| {
                let along = if against { [from, to] } else { [to, from] };
                [line(side, to, from), line(side + 4, along[0], along[1])]
            })
            .collect::<Vec<_>>();
        let all = [0, 1, 2, 3, 4, 5, 6, 7];
        let first = (0..4).map(|side| (circle(side), FORWARD));
        let along = (4..8).filter_map(|side| Some((circle(side), second?)));
        let rings = Stored {
            sides: first.chain(along).collect(),
            ..stored(&all, &all, &[], false)
        };
        let checked = with_curves(&entities, Vec::new(), |sketch, resolution| {
            compare((&shown, ShownBy::Faces), rings, sketch, resolution)
        });
        assert_eq!(
            matches!(checked, Checked::Assumed(_)),
            assumed,
            "{against} {second:?}"
        );
        assert_eq!(
            matches!(checked, Checked::Refused),
            !assumed,
            "{against} {second:?}"
        );
    }
}

#[test]
fn a_hole_that_is_picked_too_is_a_region_of_the_profile() {
    let shared = |complete| Stored {
        closed: if complete {
            vec![region(3, &[0]), disc(0)]
        } else {
            Vec::new()
        },
        holes: [circle(0)].into_iter().collect(),
        picked_holes: vec![[circle(0)].into_iter().collect()],
        ..stored(&[3, 0], &[3, 0], &[], complete)
    };
    let whole = |outer, holes| SketchProfileRegion::loops(outer, holes).unwrap();
    let regions = |regions| PlanarProfileRef::sketch_regions(sketch_id(), regions).unwrap();
    let both = regions(vec![whole(3, vec![0]), whole(0, Vec::new())]);
    for (shown, expected) in [
        (loops(&[3]), &both),
        (loops(&[3, 0]), &both),
        (regions(vec![whole(3, vec![0])]), &both),
        (
            regions(vec![region(3, &[0])]),
            &regions(vec![region(3, &[0]), whole(0, Vec::new())]),
        ),
    ] {
        let Checked::Assumed(profile) = check(&shown, shared(false)) else {
            panic!("an assumption: {shown:?}");
        };
        assert_eq!(&profile, expected);
    }
    for shown in [&[3][..], &[3, 0]] {
        let Checked::Stored(profile) = check(&loops(shown), shared(true)) else {
            panic!("the stored rings: {shown:?}");
        };
        assert_eq!(profile, both);
    }
}

#[test]
fn a_region_that_fills_a_stored_hole_needs_a_ring_that_picks_it() {
    const WITH_AREA_OUTSIDE: Option<bool> = Some(true);
    const WITH_AREA_INSIDE: Option<bool> = Some(false);
    let entry = |index: usize, reversed| (index, vec![circle(index)], reversed);
    let shown = PlanarProfileRef::sketch_regions(sketch_id(), vec![disc(0)]).unwrap();
    for (further, picked) in [
        (Vec::new(), false),
        (
            vec![entry(3, Some(false)), entry(0, WITH_AREA_OUTSIDE)],
            false,
        ),
        (
            vec![entry(3, Some(false)), entry(0, WITH_AREA_INSIDE)],
            true,
        ),
        (vec![entry(0, WITH_AREA_INSIDE)], true),
    ] {
        let case = format!("{further:?}");
        let mut rings = Stored {
            closed: vec![region(3, &[4])],
            absent: true,
            ..Stored::default()
        };
        let mut own = StoredRegion {
            exteriors: Vec::new(),
            holes: Vec::new(),
        };
        rings.take_loop(Some(&mut own), true, [entry(3, Some(false))]);
        rings.take_loop(Some(&mut own), false, [entry(0, WITH_AREA_OUTSIDE)]);
        if !further.is_empty() {
            rings.take_loop(None, true, further);
        }
        rings.take_holes(&[own]);
        let checked = check(&shown, rings);
        assert_eq!(matches!(checked, Checked::Assumed(_)), picked, "{case}");
        assert_eq!(matches!(checked, Checked::Refused), !picked, "{case}");
    }
}

#[test]
fn a_region_that_fills_a_stored_hole_is_left_out_beside_the_area_around_it() {
    let entry = |index: usize, reversed| (index, vec![circle(index)], Some(reversed));
    let around = || region(3, &[0]);
    for (beside, closed, left) in [
        (Some(around()), None, Some(1)),
        (None, Some(around()), Some(1)),
        (Some(disc(1)), None, None),
        (None, None, None),
    ] {
        let case = format!("{beside:?} {closed:?}");
        let shown = beside.into_iter().chain([disc(0)]).collect();
        let shown = PlanarProfileRef::sketch_regions(sketch_id(), shown).unwrap();
        let mut rings = Stored {
            absent: true,
            closed: closed.into_iter().collect(),
            ..Stored::default()
        };
        let mut own = StoredRegion {
            exteriors: Vec::new(),
            holes: Vec::new(),
        };
        rings.take_loop(Some(&mut own), true, [entry(3, false)]);
        rings.take_loop(Some(&mut own), false, [entry(0, true)]);
        // The ring of a further region names the hole with the area outside it.
        rings.take_loop(None, true, [entry(6, false), entry(0, true)]);
        rings.take_holes(&[own]);
        let found = match check(&shown, rings) {
            Checked::Assumed(profile) => Some(region_count(&profile)),
            Checked::Refused => None,
            _ => panic!("the regions without the hole: {case}"),
        };
        assert_eq!(found, left, "{case}");
    }
}

#[test]
fn a_shown_part_lies_in_the_area_and_beside_its_outline() {
    let ring = || region(3, &[0]);
    for (shown, area, is_part) in [
        (ring(), disc(3), true),
        (ring(), ring(), true),
        // No curve around the area is around the disc inside it.
        (disc(0), disc(3), false),
        // The two share a curve, on its two sides.
        (ring(), disc(0), false),
        // The hole of the area lies inside the disc.
        (disc(3), ring(), false),
    ] {
        let [shown, area] = [shown, area]
            .map(|region| PlanarProfileRef::sketch_regions(sketch_id(), vec![region]).unwrap());
        let part =
            with_circles(|sketch, resolution| shows_part_of(&shown, &area, sketch, resolution));
        assert_eq!(part, is_part, "{shown:?} in {area:?}");
    }
}

#[test]
fn inner_point_keeps_clearance_from_slanted_notch() {
    // Widest v-gap is (4.0, 10.0) -> v = 7.0, where the slanted strip is only
    // 0.2 wide (midpoint (5.1, 7.0), clearance ~0.051). A clearance-checked
    // search picks inside the [0, 10] x [0, 4] base (clearance ~2.0).
    let ring = vec![
        Point2::new(0.0, 0.0),
        Point2::new(10.0, 0.0),
        Point2::new(10.0, 4.0),
        Point2::new(0.2, 4.0),
        Point2::new(10.2, 10.0),
        Point2::new(10.0, 10.0),
        Point2::new(0.0, 4.0),
    ];
    let rings = [ring];
    let point = super::inner_point(&rings).expect("interior point");
    let min_dist = rings[0]
        .iter()
        .zip(rings[0].iter().cycle().skip(1))
        .map(|(&a, &b)| {
            let (ab_u, ab_v) = (b.u - a.u, b.v - a.v);
            let len_sq = ab_u * ab_u + ab_v * ab_v;
            let t = (((point.u - a.u) * ab_u + (point.v - a.v) * ab_v) / len_sq).clamp(0.0, 1.0);
            (point.u - (a.u + t * ab_u)).hypot(point.v - (a.v + t * ab_v))
        })
        .fold(f64::INFINITY, f64::min);
    assert!(
        min_dist > 0.5,
        "expected interior clearance > 0.5, got {min_dist} at {point:?}"
    );
}

#[test]
fn containment_is_exact_for_a_thin_ring_beside_a_full_arc() {
    let mut sketch = crate::design::test_support::empty_sketch(sketch_id());
    let mk_circle = |name: &str, radius: f64| {
        SketchEntity::new(
            SketchEntityId::mint(format!("synthetic:test:circle#{name}")).unwrap(),
            sketch.id.clone(),
            SketchGeometry::circle(Point2::new(0.0, 0.0), Length::new(radius).unwrap()).unwrap(),
        )
    };
    let entities = vec![mk_circle("inner", 1.0), mk_circle("outer", 1.002)];
    sketch.profiles = entities
        .iter()
        .map(|entity| {
            vec![SketchEntityUse {
                entity: entity.id().clone(),
                reversed: false,
            }]
        })
        .collect();
    let ring = SketchProfileRegion::loops(1, vec![0]).unwrap();
    let point = Point2::new(1.001, 0.0);
    let inside = crate::test_support::with_decode_context(|ctx| {
        let work = crate::design::geometry::ProfileGeometryWork::new();
        let resolution = ScopedExtrudeProfileResolution {
            entities: &entities,
            spatial_entities: &[],
            histories: &[],
            linear_tolerance: 1.0e-7,
            angular_tolerance: 1.0e-9,
            profile_work: &work,
            ctx,
        };
        super::contains(&ring, point, &sketch, resolution).unwrap()
    });
    assert_eq!(inside, Some(true), "midpoint of 0.2% ring must be inside");
    let shifted = Point2::new(0.997, 0.0);
    let inside_shifted = crate::test_support::with_decode_context(|ctx| {
        let work = crate::design::geometry::ProfileGeometryWork::new();
        let resolution = ScopedExtrudeProfileResolution {
            entities: &entities,
            spatial_entities: &[],
            histories: &[],
            linear_tolerance: 1.0e-7,
            angular_tolerance: 1.0e-9,
            profile_work: &work,
            ctx,
        };
        super::contains(&ring, shifted, &sketch, resolution).unwrap()
    });
    assert_eq!(
        inside_shifted,
        Some(false),
        "point inside the inner circle must be outside the ring"
    );
    let angle = std::f64::consts::TAU / 64.0;
    let chord_mid = Point2::new(0.996 * angle.cos(), 0.996 * angle.sin());
    let inside_chord = crate::test_support::with_decode_context(|ctx| {
        let work = crate::design::geometry::ProfileGeometryWork::new();
        let resolution = ScopedExtrudeProfileResolution {
            entities: &entities,
            spatial_entities: &[],
            histories: &[],
            linear_tolerance: 1.0e-7,
            angular_tolerance: 1.0e-9,
            profile_work: &work,
            ctx,
        };
        super::contains(&ring, chord_mid, &sketch, resolution).unwrap()
    });
    assert_eq!(
        inside_chord,
        Some(false),
        "point inside the outer circle chord gap must not be judged outside the inner disc incorrectly"
    );
    let outer_ring_mid = Point2::new(1.0005 * angle.cos(), 1.0005 * angle.sin());
    let inside_outer_mid = crate::test_support::with_decode_context(|ctx| {
        let work = crate::design::geometry::ProfileGeometryWork::new();
        let resolution = ScopedExtrudeProfileResolution {
            entities: &entities,
            spatial_entities: &[],
            histories: &[],
            linear_tolerance: 1.0e-7,
            angular_tolerance: 1.0e-9,
            profile_work: &work,
            ctx,
        };
        super::contains(&ring, outer_ring_mid, &sketch, resolution).unwrap()
    });
    assert_eq!(
        inside_outer_mid,
        Some(true),
        "point between outer circle and its 32-chord approximation must still be inside the ring"
    );
}

/// The second spline runs against the first one and the third one beside it.
#[test]
fn a_spline_lies_on_another_one_that_runs_along_it() {
    let spline = |index: usize, poles: [(f64, f64); 3]| {
        let curve = PcurveNurbs::from_lanes(
            2,
            vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            poles.map(|(u, v)| Point2::new(u, v)).to_vec(),
            None::<Vec<f64>>,
            false,
        )
        .unwrap();
        let geometry = SketchGeometry::Curve(PlanarCurve::Nurbs(curve));
        SketchEntity::new(circle(index), sketch_id(), geometry)
    };
    let entities = [
        spline(0, [(0.0, 0.0), (1.0, 2.0), (2.0, 0.0)]),
        spline(1, [(2.0, 0.0), (1.0, 2.0), (0.0, 0.0)]),
        spline(2, [(0.0, 0.0), (1.0, 2.1), (2.0, 0.0)]),
    ];
    let work = ProfileGeometryWork::new();
    crate::test_support::with_decode_context(|ctx| {
        let resolution = ScopedExtrudeProfileResolution {
            entities: &entities,
            spatial_entities: &[],
            histories: &[],
            linear_tolerance: LINEAR_TOLERANCE,
            angular_tolerance: ANGULAR_TOLERANCE,
            profile_work: &work,
            ctx,
        };
        let lies = |curve: usize, other: usize| {
            lies_on(&circle(curve), [circle(other)].iter(), resolution)
        };
        assert!(lies(0, 1));
        assert!(lies(1, 0));
        assert!(!lies(0, 2));
    });
}
