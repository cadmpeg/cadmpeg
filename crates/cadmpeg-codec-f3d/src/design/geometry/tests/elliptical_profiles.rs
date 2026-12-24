// SPDX-License-Identifier: Apache-2.0
//! Profile loops that hold an ellipse or an arc of one (`docs/formats/f3d.md`).

use std::f64::consts::{FRAC_PI_2, PI};

use super::super::{ClosedSketchProfiles, ExcludedIsland};
use super::*;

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
