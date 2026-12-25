// SPDX-License-Identifier: Apache-2.0

use super::{compare, inner, Checked, Inner, Stored, StoredRegion, StoredRing};
use crate::design::geometry::ProfileGeometryWork;
use crate::design::profile_select::ExtrudeProfileResolution;
use crate::design::profiles::{PlanarProfileRef, SketchProfileBoundaryUse, SketchProfileRegion};
use crate::design::sketches::{Sketch, SketchEntity, SketchEntityUse, SketchGeometry};
use cadmpeg_ir::design::ids::{SketchEntityId, SketchId};
use cadmpeg_ir::geometry::procedural_curves::DirectedParameterRange;
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::scalar::Length;
use std::collections::{HashMap, HashSet};

const LINEAR_TOLERANCE: f64 = 1.0e-7;
const ANGULAR_TOLERANCE: f64 = 1.0e-9;

const CIRCLES: [((f64, f64), f64); 6] = [
    ((0.0, 3.5), 1.0),
    ((20.0, 0.0), 2.0),
    ((30.0, 0.0), 2.0),
    ((0.0, 0.0), 5.0),
    ((0.0, 3.5), 1.2),
    ((0.0, 3.5), 0.5),
];
const LOOPS: usize = 4;

fn circle(index: usize) -> SketchEntityId {
    SketchEntityId::mint(format!("f3d:model:sketch-entity#{index}")).unwrap()
}

fn region(outer: usize, holes: &[usize]) -> SketchProfileRegion {
    let ring = |index| {
        vec![SketchProfileBoundaryUse {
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
        holes: HashSet::new(),
        exteriors: outline
            .iter()
            .map(|index| HashSet::from([circle(*index)]))
            .collect(),
        picked_holes: Vec::new(),
        hole_lost: Vec::new(),
        sides: HashMap::new(),
        closed: closed.iter().copied().map(disc).collect(),
        assumed: Vec::new(),
        complete,
        absent: false,
    }
}

fn check(shown: &PlanarProfileRef, stored: Stored) -> Checked {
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
    let sketch = Sketch {
        id: sketch_id(),
        name: None,
        visible: None,
        frame: crate::design::test_support::sketch_frame(),
        origin: None,
        profiles: (0..LOOPS)
            .map(|index| {
                vec![SketchEntityUse {
                    entity: circle(index),
                    reversed: false,
                }]
            })
            .collect(),
        native_ref: None,
    };
    let work = ProfileGeometryWork::new();
    let scope_histories = HashMap::new();
    crate::test_support::with_decode_context(|ctx| {
        let resolution = ExtrudeProfileResolution {
            entities: &entities,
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
        compare(shown, stored, &sketch, resolution)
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

fn ring_with_hole() -> Stored {
    Stored {
        closed: vec![region(3, &[0])],
        holes: HashSet::from([circle(0)]),
        exteriors: vec![HashSet::from([circle(3)])],
        ..stored(&[3, 0], &[3, 0], &[], true)
    }
}

#[test]
fn closed_rings_replace_regions_that_cover_more() {
    let whole = |outer, holes: &[u32]| SketchProfileRegion::loops(outer, holes.to_vec()).unwrap();
    for shown in [
        vec![whole(3, &[0]), whole(0, &[])],
        vec![whole(3, &[]), whole(0, &[])],
        vec![region(3, &[0]), disc(0)],
    ] {
        let shown = PlanarProfileRef::sketch_regions(sketch_id(), shown).unwrap();
        let Checked::Stored(profile) = check(&shown, ring_with_hole()) else {
            panic!("the stored ring: {shown:?}");
        };
        assert_eq!(region_count(&profile), 1);
    }
    assert!(matches!(
        check(&loops(&[3, 0]), ring_with_hole()),
        Checked::Stored(_)
    ));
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
                .then(|| HashSet::from([circle(3)]))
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
            hole_lost: vec![HashSet::from([circle(3)])],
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
            hole_lost: vec![HashSet::from([circle(3)])],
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
        hole_lost: vec![HashSet::new()],
        ..stored(&[4], &[4], &[4], false)
    };
    let Checked::Assumed(profile) = check(&shown, rings) else {
        panic!("an assumption: the closed part");
    };
    assert_eq!(profile, regions(vec![region(3, &[4]), disc(4)]));
}

#[test]
fn an_inner_loop_that_is_a_region_of_its_own_stays_in_the_profile() {
    let rings = Stored {
        absent: true,
        hole_lost: vec![HashSet::from([circle(3)])],
        ..stored(&[3, 0], &[3, 0], &[0], false)
    };
    let Checked::Assumed(profile) = check(&loops(&[3, 0]), rings) else {
        panic!("an assumption");
    };
    assert_eq!(region_count(&profile), 2);
}

#[test]
fn closed_parts_of_a_whole_loop_stay_divided() {
    let rings = Stored {
        closed: vec![region(3, &[0]), disc(0)],
        ..stored(&[3], &[3, 0], &[], true)
    };
    let Checked::Stored(profile) = check(&loops(&[3]), rings) else {
        panic!("the stored rings");
    };
    assert_eq!(region_count(&profile), 2);
}

#[test]
fn a_ring_with_a_reversed_curve_is_measured_along_the_ring() {
    let half = |reversed: bool| {
        let use_ = |from: f64, to: f64| SketchProfileBoundaryUse {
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
fn regions_that_no_open_ring_contradicts_are_assumed() {
    let Checked::Assumed(profile) = check(&loops(&[1]), stored(&[1], &[1, 2], &[], false)) else {
        panic!("an assumption");
    };
    assert_eq!(region_count(&profile), 1);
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

/// The rings of a part can close with an assumption only. The profile is then
/// not read without this part.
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
fn a_region_inside_a_part_that_is_not_shown_is_refused() {
    let shown = PlanarProfileRef::sketch_regions(sketch_id(), vec![disc(0)]).unwrap();
    let parts = stored(&[0], &[0, 3], &[3], false);
    assert!(matches!(check(&shown, parts), Checked::Refused));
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
            sides: HashMap::from([(circle(0), sides)]),
            ..stored(&[3, 0], &[3, 0], &[], false)
        };
        let checked = check(&shown, rings);
        assert_eq!(matches!(checked, Checked::Assumed(_)), assumed, "{sides:?}");
    }
}

const MISSING: usize = CIRCLES.len();

#[test]
fn a_shown_region_without_a_measure_refuses_a_closed_part() {
    let shown = PlanarProfileRef::sketch_regions(sketch_id(), vec![disc(MISSING)]).unwrap();
    for (closed, assumed) in [(&[][..], true), (&[1], false)] {
        let rings = stored(&[MISSING], &[MISSING, 1], closed, false);
        let checked = check(&shown, rings);
        assert_eq!(matches!(checked, Checked::Assumed(_)), assumed);
        assert_eq!(matches!(checked, Checked::Refused), !assumed);
    }
}

#[test]
fn a_region_without_a_measure_shows_no_other_side() {
    let shown =
        PlanarProfileRef::sketch_regions(sketch_id(), vec![disc(1), disc(MISSING)]).unwrap();
    for (sides, assumed) in [(&[1][..], false), (&[1, MISSING], true)] {
        let rings = Stored {
            sides: sides
                .iter()
                .map(|index| (circle(*index), [false, true]))
                .collect(),
            ..stored(&[1, MISSING], &[1, MISSING], &[], false)
        };
        let checked = check(&shown, rings);
        assert_eq!(matches!(checked, Checked::Assumed(_)), assumed, "{sides:?}");
        assert_eq!(matches!(checked, Checked::Refused), !assumed, "{sides:?}");
    }
}

#[test]
fn the_stored_rings_decide_what_an_inner_loop_is() {
    const NO: bool = false;
    const YES: bool = true;
    for (case, expected) in [
        ([NO, NO, NO, NO], Inner::Part),
        ([NO, NO, NO, YES], Inner::Part),
        ([NO, NO, YES, NO], Inner::Hole),
        ([NO, NO, YES, YES], Inner::Hole),
        ([NO, YES, NO, NO], Inner::Hole),
        ([NO, YES, NO, YES], Inner::Hole),
        ([NO, YES, YES, NO], Inner::Hole),
        ([NO, YES, YES, YES], Inner::Hole),
        ([YES, NO, NO, NO], Inner::Part),
        ([YES, NO, NO, YES], Inner::Region),
        ([YES, NO, YES, NO], Inner::Part),
        ([YES, NO, YES, YES], Inner::Region),
        ([YES, YES, NO, NO], Inner::HoleAndRegion),
        ([YES, YES, NO, YES], Inner::HoleAndRegion),
        ([YES, YES, YES, NO], Inner::HoleAndRegion),
        ([YES, YES, YES, YES], Inner::HoleAndRegion),
    ] {
        assert_eq!(inner(case), expected, "{case:?}");
    }
}

#[test]
fn a_shown_hole_is_no_region_of_its_own() {
    let whole = |outer, holes: &[u32]| SketchProfileRegion::loops(outer, holes.to_vec()).unwrap();
    let regions = |regions| PlanarProfileRef::sketch_regions(sketch_id(), regions).unwrap();
    for (shown, expected) in [
        (loops(&[3, 0]), whole(3, &[0])),
        (regions(vec![whole(3, &[0]), whole(0, &[])]), whole(3, &[0])),
        (regions(vec![whole(3, &[]), whole(0, &[])]), whole(3, &[0])),
        (regions(vec![region(3, &[0]), disc(0)]), region(3, &[0])),
    ] {
        let rings = Stored {
            closed: Vec::new(),
            complete: false,
            ..ring_with_hole()
        };
        let Checked::Assumed(profile) = check(&shown, rings) else {
            panic!("an assumption: {shown:?}");
        };
        assert_eq!(profile, regions(vec![expected]));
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
        holes: HashSet::from([circle(0)]),
        picked_holes: vec![HashSet::from([circle(0)])],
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
fn a_hole_ring_around_another_selected_region_is_picked() {
    type Case = (
        &'static [usize],
        &'static [u32],
        &'static [usize],
        bool,
        bool,
    );
    const CASES: [Case; 8] = [
        (&[], &[1, 2], &[], false, false),
        (&[], &[1, 9], &[], false, false),
        (&[], &[9], &[], false, true),
        (&[], &[1, 9], &[1], false, true),
        (&[0], &[1, 2], &[0], true, false),
        (&[0], &[1, 9], &[0], true, false),
        (&[0], &[1, 9], &[0, 1], false, false),
        (&[0], &[9], &[], false, false),
    ];
    let ring = |names: &[u32], held: &[usize]| StoredRing {
        names: names.iter().copied().collect(),
        held: held.iter().copied().map(circle).collect(),
    };
    for (held, names, other_held, picked, lost) in CASES {
        let mut rings = stored(&[], &[], &[], false);
        rings.take_holes(&[
            StoredRegion {
                exteriors: vec![ring(&[3], &[3])],
                holes: vec![ring(&[1, 2], held)],
            },
            StoredRegion {
                exteriors: vec![ring(names, other_held)],
                holes: Vec::new(),
            },
        ]);
        let case = (held, names, other_held);
        assert_eq!(!rings.picked_holes.is_empty(), picked, "{case:?}");
        assert_eq!(!rings.hole_lost.is_empty(), lost, "{case:?}");
    }
}

#[test]
fn a_lost_hole_ring_belongs_to_its_region() {
    let elsewhere = Stored {
        absent: true,
        hole_lost: vec![HashSet::from([circle(1)])],
        ..stored(&[1, 3], &[1, 3], &[3], false)
    };
    let Checked::Assumed(profile) = check(&loops(&[1, 3]), elsewhere) else {
        panic!("an assumption");
    };
    let whole = |outer, holes| SketchProfileRegion::loops(outer, holes).unwrap();
    assert_eq!(
        profile,
        PlanarProfileRef::sketch_regions(
            sketch_id(),
            vec![whole(1, Vec::new()), whole(3, Vec::new())]
        )
        .unwrap()
    );
    let without_curves = Stored {
        absent: true,
        exteriors: vec![HashSet::new()],
        hole_lost: vec![HashSet::new()],
        ..stored(&[], &[], &[], false)
    };
    let Checked::Assumed(profile) = check(&loops(&[3]), without_curves) else {
        panic!("an assumption");
    };
    assert_eq!(
        profile,
        PlanarProfileRef::sketch_regions(sketch_id(), vec![whole(3, vec![0])]).unwrap()
    );
}
