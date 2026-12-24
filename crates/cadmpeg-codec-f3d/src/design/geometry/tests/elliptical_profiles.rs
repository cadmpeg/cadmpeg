// SPDX-License-Identifier: Apache-2.0
//! Profile loops that hold an ellipse or an arc of one (`docs/formats/f3d.md`).

use std::f64::consts::{FRAC_PI_2, PI};

use super::super::{ClosedSketchProfiles, ExcludedIsland};
use super::*;
use crate::design::profile_select::{selection_containing_points, ResolvedProfileSelection};

fn ellipse(
    sketch: &SketchId,
    id: &str,
    center: (f64, f64),
    major: [f64; 2],
    radii: [f64; 2],
    range: Option<[f64; 2]>,
) -> SketchEntity {
    SketchEntity::new(
        SketchEntityId::mint(id).unwrap(),
        sketch.clone(),
        SketchGeometry::Curve(PlanarCurve::Ellipse {
            center: FinitePoint2::new(Point2::new(center.0, center.1)).unwrap(),
            major: UnitVector2::new(major).unwrap(),
            radii: radii.map(positive_radius),
            range: range.map(|range| range.map(|angle| Angle::new(angle).unwrap())),
        }),
    )
}

fn sketch_id() -> SketchId {
    SketchId::mint("f3d:model:sketch#elliptical").unwrap()
}

fn profiles_of(sketch: &SketchId, entities: &[SketchEntity]) -> ClosedSketchProfiles {
    crate::test_support::with_decode_context(|ctx| {
        closed_sketch_profiles(ctx, sketch, entities, 1.0e-6)
    })
    .unwrap()
}

/// The identities of the curves of each profile, in the order of the identities.
fn members(profiles: &ClosedSketchProfiles) -> Vec<Vec<&str>> {
    let mut members = profiles
        .iter()
        .map(|profile| {
            let mut ids = profile
                .iter()
                .filter_map(|use_| use_.entity.as_str().rsplit('#').next())
                .collect::<Vec<_>>();
            ids.sort_unstable();
            ids
        })
        .collect::<Vec<_>>();
    members.sort_unstable();
    members
}

/// The four sides of the rectangle from (-10, -8) to (10, 8).
fn rectangle(sketch: &SketchId) -> Vec<SketchEntity> {
    let corners = [(-10.0, -8.0), (10.0, -8.0), (10.0, 8.0), (-10.0, 8.0)];
    (0..4)
        .map(|index| {
            line_entity(
                sketch,
                &format!("synthetic:test:id#side-{index}"),
                corners[index],
                corners[(index + 1) % 4],
            )
        })
        .collect()
}

/// The sketch of `entities` with the profile loops that they close.
fn sketch_of(id: SketchId, entities: &[SketchEntity]) -> Sketch {
    let profiles = profiles_of(&id, entities).profiles;
    Sketch {
        id,
        name: None,
        visible: None,
        frame: crate::design::sketches::SketchFrame::new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .unwrap(),
        origin: None,
        profiles,
        native_ref: None,
    }
}

#[test]
fn a_full_ellipse_is_a_one_curve_loop() {
    let id = sketch_id();
    let oval = ellipse(
        &id,
        "synthetic:test:id#oval",
        (3.0, 4.0),
        [0.6, 0.8],
        [6.0, 2.0],
        None,
    );
    let entities = [oval];
    let profiles = profiles_of(&id, &entities);
    assert_eq!(members(&profiles), [["oval"]]);
    assert!(profiles.unprofiled.is_empty());
}

#[test]
fn an_elliptical_arc_and_its_chord_close_a_loop() {
    // The major axis runs along v: the arc runs from (0, 6) over (-2, 0) to
    // (0, -6).
    let id = sketch_id();
    let entities = [
        ellipse(
            &id,
            "synthetic:test:id#arc",
            (0.0, 0.0),
            [0.0, 1.0],
            [6.0, 2.0],
            Some([0.0, PI]),
        ),
        line_entity(&id, "synthetic:test:id#chord", (0.0, 6.0), (0.0, -6.0)),
    ];
    let profiles = profiles_of(&id, &entities);
    assert_eq!(members(&profiles), [["arc", "chord"]]);
    let reversed = profiles[0].iter().filter(|use_| use_.reversed).count();
    assert_eq!(reversed, 1);
}

#[test]
fn two_elliptical_arcs_and_a_divider_bound_two_loops() {
    let id = sketch_id();
    let quarter =
        |name: &str, range| ellipse(&id, name, (0.0, 0.0), [1.0, 0.0], [10.0, 6.0], Some(range));
    let entities = [
        quarter("synthetic:test:id#arc-right", [0.0, FRAC_PI_2]),
        quarter("synthetic:test:id#arc-left", [FRAC_PI_2, PI]),
        line_entity(&id, "synthetic:test:id#divider", (0.0, 6.0), (0.0, 0.0)),
        line_entity(&id, "synthetic:test:id#right", (0.0, 0.0), (10.0, 0.0)),
        line_entity(&id, "synthetic:test:id#left", (-10.0, 0.0), (0.0, 0.0)),
    ];
    assert_eq!(
        members(&profiles_of(&id, &entities)),
        [
            ["arc-left", "divider", "left"],
            ["arc-right", "divider", "right"]
        ]
    );
}

#[test]
fn a_shared_tangent_orders_an_elliptical_and_a_circular_arc_by_curvature() {
    // Both arcs leave (10, 0) along +v. The curvature there is 10 / 36 for the
    // ellipse and 1 / 10 for the circle, so the ellipse lies inside the circle.
    let id = sketch_id();
    let entities = [
        ellipse(
            &id,
            "synthetic:test:id#ellipse",
            (0.0, 0.0),
            [1.0, 0.0],
            [10.0, 6.0],
            Some([0.0, PI]),
        ),
        SketchEntity::new(
            SketchEntityId::mint("synthetic:test:id#circle").unwrap(),
            id.clone(),
            SketchGeometry::arc(
                Point2::new(0.0, 0.0),
                Length::new(10.0).unwrap(),
                Angle::new(0.0).unwrap(),
                Angle::new(PI).unwrap(),
            )
            .unwrap(),
        ),
        line_entity(&id, "synthetic:test:id#chord", (-10.0, 0.0), (10.0, 0.0)),
    ];
    assert_eq!(
        members(&profiles_of(&id, &entities)),
        [["chord", "ellipse"], ["circle", "ellipse"]]
    );
}

#[test]
fn an_elliptical_arc_and_its_osculating_circle_order_by_the_side_they_leave_to() {
    // The curvature of the ellipse at (10, 0) is 10 / 36, that of the circle.
    // The circle lies inside the ellipse beyond that point.
    let id = sketch_id();
    for [oval, round] in [["a-oval", "b-round"], ["b-oval", "a-round"]] {
        let entities = [
            ellipse(
                &id,
                &format!("synthetic:test:id#{oval}"),
                (0.0, 0.0),
                [1.0, 0.0],
                [10.0, 6.0],
                Some([0.0, PI]),
            ),
            SketchEntity::new(
                SketchEntityId::mint(format!("synthetic:test:id#{round}")).unwrap(),
                id.clone(),
                SketchGeometry::arc(
                    Point2::new(6.4, 0.0),
                    Length::new(3.6).unwrap(),
                    Angle::new(0.0).unwrap(),
                    Angle::new(PI).unwrap(),
                )
                .unwrap(),
            ),
            line_entity(&id, "synthetic:test:id#short", (2.8, 0.0), (10.0, 0.0)),
            line_entity(&id, "synthetic:test:id#long", (-10.0, 0.0), (2.8, 0.0)),
        ];
        let mut expected = [vec![oval, round, "long"], vec![round, "short"]];
        for loop_ in &mut expected {
            loop_.sort_unstable();
        }
        expected.sort_unstable();
        assert_eq!(members(&profiles_of(&id, &entities)), expected);
    }
}

/// A spline from (10, 0) to (30, 0) and the line back.
fn spline_loop(id: &SketchId) -> Vec<SketchEntity> {
    let spline = PcurveNurbs::from_lanes(
        2,
        vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
        vec![
            Point2::new(10.0, 0.0),
            Point2::new(20.0, -10.0),
            Point2::new(30.0, 0.0),
        ],
        None::<Vec<f64>>,
        false,
    )
    .unwrap();
    vec![
        SketchEntity::new(
            SketchEntityId::mint("synthetic:test:id#spline").unwrap(),
            id.clone(),
            SketchGeometry::Curve(PlanarCurve::Nurbs(spline)),
        ),
        line_entity(id, "synthetic:test:id#back", (30.0, 0.0), (10.0, 0.0)),
    ]
}

/// The upper half of the ellipse around `center` with the horizontal radius
/// `radius`.
fn upper_arc(id: &SketchId, center: (f64, f64), radius: f64) -> SketchEntity {
    ellipse(
        id,
        "synthetic:test:id#arc",
        center,
        [1.0, 0.0],
        [radius, 5.0],
        Some([0.0, PI]),
    )
}

#[test]
fn an_elliptical_arc_with_a_free_end_leaves_a_spline_loop() {
    let id = sketch_id();
    let mut entities = spline_loop(&id);
    let alone = profiles_of(&id, &entities).profiles;
    assert_eq!(alone.len(), 1);
    entities.push(upper_arc(&id, (0.0, 0.0), 10.0));
    assert_eq!(profiles_of(&id, &entities).profiles, alone);
}

#[test]
fn a_line_with_a_free_end_leaves_a_spline_loop() {
    let id = sketch_id();
    let mut entities = spline_loop(&id);
    let alone = profiles_of(&id, &entities).profiles;
    entities.push(line_entity(
        &id,
        "synthetic:test:id#tail",
        (30.0, 0.0),
        (40.0, 5.0),
    ));
    assert_eq!(profiles_of(&id, &entities).profiles, alone);
}

#[test]
fn a_spline_loop_that_an_elliptical_arc_divides_is_no_loop() {
    let id = sketch_id();
    let mut entities = spline_loop(&id);
    entities.push(upper_arc(&id, (20.0, 0.0), 10.0));
    assert!(profiles_of(&id, &entities).profiles.is_empty());
}

fn full(id: &SketchId, name: &str, center: (f64, f64), radii: [f64; 2]) -> SketchEntity {
    ellipse(
        id,
        &format!("synthetic:test:id#{name}"),
        center,
        [1.0, 0.0],
        radii,
        None,
    )
}

/// The upper half of an ellipse inside [`rectangle`], closed by its chord.
fn half_ellipse(id: &SketchId) -> Vec<SketchEntity> {
    vec![
        ellipse(
            id,
            "synthetic:test:id#half",
            (0.0, 0.0),
            [1.0, 0.0],
            [7.0, 4.0],
            Some([0.0, PI]),
        ),
        line_entity(id, "synthetic:test:id#half-base", (-7.0, 0.0), (7.0, 0.0)),
    ]
}

/// The outer loop and the holes of the region that `points` select. A loop has
/// the name of the first of its curves.
fn selected(entities: &[SketchEntity], points: &[(f64, f64)]) -> Option<(String, Vec<String>)> {
    let sketch = sketch_of(sketch_id(), entities);
    let points = points
        .iter()
        .map(|(u, v)| Point3::new(*u, *v, 0.0))
        .collect::<Vec<_>>();
    let work = local_profile_work();
    let selection = crate::test_support::with_decode_context(|ctx| {
        selection_containing_points(&sketch, entities, &points, 1.0e-6, &work, ctx)
    })
    .unwrap();
    work.finish_selection();
    assert!(work.losses().is_empty());
    let name = |index: u32| {
        let profile = &sketch.profiles[usize::try_from(index).unwrap()];
        let mut names = profile
            .iter()
            .filter_map(|use_| use_.entity.as_str().rsplit('#').next())
            .collect::<Vec<_>>();
        names.sort_unstable();
        names[0].to_owned()
    };
    match selection? {
        ResolvedProfileSelection::Loops(loops) => {
            assert_eq!(loops.len(), 1);
            Some((name(loops[0]), Vec::new()))
        }
        ResolvedProfileSelection::Regions(regions) => {
            let [SketchProfileRegion::Loops { loops }] = regions.as_slice() else {
                panic!("one region of whole loops, not {regions:?}");
            };
            let holes = loops.holes().iter().map(|hole| name(*hole)).collect();
            Some((name(loops.outer()), holes))
        }
    }
}

#[test]
fn a_point_in_or_on_an_ellipse_selects_the_ellipse() {
    let id = sketch_id();
    let hole = || full(&id, "hole", (0.0, 0.0), [7.0, 4.0]);
    let in_plate = [rectangle(&id), vec![hole()]].concat();
    let in_ellipse = vec![full(&id, "outer", (0.0, 0.0), [20.0, 12.0]), hole()];
    let alone = vec![hole()];
    // The chords of an ellipse run from (7, 0) to the point at the parameter
    // 2π, which rounding puts below the axis.
    for (name, entities, points) in [
        ("the centre", &in_plate, vec![(0.0, 0.0)]),
        ("a point below the axis", &in_plate, vec![(1.0, -1.0e-16)]),
        ("a point on it", &in_plate, vec![(7.0, 0.0)]),
        (
            "one point on it twice",
            &in_plate,
            vec![(7.0, 0.0), (7.0, 0.0)],
        ),
        ("on it in an ellipse", &in_ellipse, vec![(7.0, 0.0)]),
        (
            "below the axis in an ellipse",
            &in_ellipse,
            vec![(1.0, -1.0e-16)],
        ),
        ("on it alone", &alone, vec![(7.0, 0.0)]),
    ] {
        let expected = Some(("hole".to_owned(), Vec::new()));
        assert_eq!(selected(entities, &points), expected, "{name}");
    }
    let ring = Some(("side-0".to_owned(), vec!["hole".to_owned()]));
    assert_eq!(selected(&in_plate, &[(0.0, 6.0)]), ring);
}

#[test]
fn a_point_in_the_tube_of_an_ellipse_selects_nothing() {
    // The chords lie within 0.0032 of the ellipse.
    let id = sketch_id();
    let hole = full(&id, "hole", (0.0, 0.0), [7.0, 4.0]);
    let entities = [rectangle(&id), vec![hole]].concat();
    for u in [6.999, 7.001] {
        assert_eq!(selected(&entities, &[(u, 0.0)]), None);
    }
}

#[test]
fn a_loop_that_another_loop_crosses_bounds_no_region() {
    let id = sketch_id();
    let entities = [
        full(&id, "left", (0.0, 0.0), [10.0, 6.0]),
        full(&id, "right", (8.0, 0.0), [10.0, 6.0]),
    ];
    for u in [-5.0, 4.0, 13.0] {
        assert_eq!(selected(&entities, &[(u, 0.0)]), None);
    }
}

#[test]
fn a_loop_beside_another_loop_bounds_its_own_region() {
    let id = sketch_id();
    let quarter = |name: &str, range| {
        let id_text = format!("synthetic:test:id#{name}");
        ellipse(
            &id,
            &id_text,
            (0.0, 0.0),
            [1.0, 0.0],
            [10.0, 6.0],
            Some(range),
        )
    };
    let entities = [
        quarter("arc-right", [0.0, FRAC_PI_2]),
        quarter("arc-left", [FRAC_PI_2, PI]),
        line_entity(&id, "synthetic:test:id#divider", (0.0, 6.0), (0.0, 0.0)),
        line_entity(&id, "synthetic:test:id#right", (0.0, 0.0), (10.0, 0.0)),
        line_entity(&id, "synthetic:test:id#left", (-10.0, 0.0), (0.0, 0.0)),
    ];
    let left = Some(("arc-left".to_owned(), Vec::new()));
    assert_eq!(selected(&entities, &[(-4.0, 2.0)]), left);
    let right = Some(("arc-right".to_owned(), Vec::new()));
    assert_eq!(selected(&entities, &[(4.0, 2.0)]), right);
}

#[test]
fn a_loop_with_an_elliptical_arc_is_a_hole_of_the_loop_around_it() {
    let id = sketch_id();
    let entities = [rectangle(&id), half_ellipse(&id)].concat();
    let half = Some(("half".to_owned(), Vec::new()));
    assert_eq!(selected(&entities, &[(0.0, 2.0)]), half);
    let ring = Some(("side-0".to_owned(), vec!["half".to_owned()]));
    assert_eq!(selected(&entities, &[(0.0, -4.0)]), ring);
}

#[test]
fn an_ellipse_inside_a_rectangle_is_a_hole_of_its_region() {
    let id = sketch_id();
    let mut entities = rectangle(&id);
    entities.push(ellipse(
        &id,
        "synthetic:test:id#tilted",
        (0.0, 0.0),
        [0.6, 0.8],
        [7.0, 2.0],
        None,
    ));
    let sketch = sketch_of(id, &entities);
    let loop_of = |curves: usize| {
        sketch
            .profiles
            .iter()
            .position(|profile| profile.len() == curves)
            .and_then(|index| u32::try_from(index).ok())
            .unwrap()
    };
    let region_at = |u: f64, v: f64| {
        crate::test_support::with_decode_context(|ctx| {
            region_containing_points(
                &sketch,
                &entities,
                &[Point3::new(u, v, 0.0)],
                1.0e-6,
                &local_profile_work(),
                ctx,
            )
        })
        .unwrap()
    };
    // (4, 5) lies 6.4 along the major axis and 0.2 across it.
    let inner = Some(SketchProfileRegion::loops(loop_of(1), Vec::new()).unwrap());
    let outer = Some(SketchProfileRegion::loops(loop_of(4), vec![loop_of(1)]).unwrap());
    assert_eq!(region_at(0.0, 0.0), inner);
    assert_eq!(region_at(4.0, 5.0), inner);
    assert_eq!(region_at(4.0, 0.0), outer);
}

#[test]
fn an_ellipse_relates_to_the_faces_of_the_other_loops_by_its_box() {
    // The half extents of the tilted ellipse are 4.49 and 5.73.
    for (u, expected) in [
        (0.0, ExcludedIsland::Present),
        (20.0, ExcludedIsland::Absent),
        (10.0, ExcludedIsland::Possible),
    ] {
        let id = sketch_id();
        let mut entities = rectangle(&id);
        entities.push(ellipse(
            &id,
            "synthetic:test:id#tilted",
            (u, 0.0),
            [0.6, 0.8],
            [7.0, 2.0],
            None,
        ));
        let sketch = sketch_of(id, &entities);
        let faces = crate::test_support::with_decode_context(|ctx| {
            sketch_arrangement_faces(&sketch, &entities, 1.0e-6, &local_profile_work(), ctx)
        })
        .unwrap()
        .unwrap();
        assert_eq!(faces.len(), 1);
        assert!(faces[0].excluded_island == expected, "ellipse at {u}");
    }
}
