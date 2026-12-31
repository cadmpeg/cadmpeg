// SPDX-License-Identifier: Apache-2.0

use super::super::{
    arrangement_region_containing_points, arrangement_region_matching_curve_program,
    atomic_regions_with, closed_sketch_profiles, sketch_arrangement_faces, ProfileGeometryWork,
};
use super::EllipticalArcs;
use crate::design::profiles::SketchProfileRegion;
use crate::design::sketches::{Sketch, SketchEntity, SketchGeometry};
use crate::design::test_support::sketch_with_loops;
use cadmpeg_ir::design::ids::{SketchEntityId, SketchId};
use cadmpeg_ir::design::ops::sketch::PlanarCurve;
use cadmpeg_ir::geometry::pcurve::PcurveNurbs;
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::scalar::{Angle, FinitePoint2, PositiveLength, UnitVector2};
use std::collections::BTreeSet;
use std::f64::consts::{FRAC_PI_2, PI, TAU};

const TOLERANCE: f64 = 1.0e-6;

fn sketch_id() -> SketchId {
    SketchId::mint("f3d:model:sketch#elliptical-arcs").unwrap()
}

fn sketch() -> Sketch {
    sketch_with_loops(sketch_id(), &[])
}

fn entity_id(name: &str) -> SketchEntityId {
    SketchEntityId::mint(format!("synthetic:test:id#{name}")).unwrap()
}

fn entity(name: &str, geometry: SketchGeometry) -> SketchEntity {
    SketchEntity::new(entity_id(name), sketch_id(), geometry)
}

fn arc_about(name: &str, center: [f64; 2], radii: [f64; 2], range: [f64; 2]) -> SketchEntity {
    entity(
        name,
        SketchGeometry::Curve(PlanarCurve::Ellipse {
            center: FinitePoint2::new(Point2::new(center[0], center[1])).unwrap(),
            major: UnitVector2::new([1.0, 0.0]).unwrap(),
            radii: radii.map(|radius| PositiveLength::new(radius).unwrap()),
            range: Some(range.map(|angle| Angle::new(angle).unwrap())),
        }),
    )
}

fn arc(name: &str, radii: [f64; 2], range: [f64; 2]) -> SketchEntity {
    arc_about(name, [0.0, 0.0], radii, range)
}

fn line(name: &str, start: [f64; 2], end: [f64; 2]) -> SketchEntity {
    entity(
        name,
        SketchGeometry::line(Point2::new(start[0], start[1]), Point2::new(end[0], end[1])).unwrap(),
    )
}

fn polyline_spline(name: &str, poles: [[f64; 2]; 3]) -> SketchEntity {
    entity(
        name,
        SketchGeometry::Curve(PlanarCurve::Nurbs(
            PcurveNurbs::from_lanes(
                1,
                vec![0.0, 0.0, 0.5, 1.0, 1.0],
                poles.map(|[u, v]| Point2::new(u, v)).to_vec(),
                None::<Vec<f64>>,
                false,
            )
            .unwrap(),
        )),
    )
}

/// The number of profile loops and the number of arrangement faces.
fn loops_and_faces(entities: &[SketchEntity]) -> (usize, usize) {
    let work = ProfileGeometryWork::new();
    crate::test_support::with_decode_context(|ctx| {
        let loops = closed_sketch_profiles(ctx, &sketch_id(), entities, TOLERANCE)
            .unwrap()
            .len();
        let faces = sketch_arrangement_faces(&sketch(), entities, TOLERANCE, &work, ctx)
            .unwrap()
            .map_or(0, |faces| faces.len());
        (loops, faces)
    })
}

/// The curves around each atomic region, and whether a curve outside the
/// arrangement can lie in the region.
fn atomic(
    entities: &[SketchEntity],
    arcs: EllipticalArcs,
) -> Vec<(BTreeSet<SketchEntityId>, bool)> {
    let work = ProfileGeometryWork::new();
    crate::test_support::with_decode_context(|ctx| {
        atomic_regions_with(&sketch(), entities, arcs, TOLERANCE, &work, ctx)
    })
    .unwrap()
    .expect("the arrangement")
    .iter()
    .map(|region| {
        let curves = region.boundary.iter().map(|use_| use_.entity.clone());
        (curves.collect(), region.island_absence_assumed)
    })
    .collect()
}

#[test]
fn half_ellipse_closed_by_its_axis_line_bounds_one_region() {
    let entities = [
        arc("half", [3.0, 2.0], [0.0, PI]),
        line("axis", [-3.0, 0.0], [3.0, 0.0]),
    ];
    assert_eq!(loops_and_faces(&entities), (1, 1));
}

#[test]
fn two_elliptical_arcs_that_meet_at_their_ends_bound_one_region() {
    let entities = [
        arc("upper", [3.0, 2.0], [0.0, PI]),
        arc("lower", [3.0, 1.0], [PI, TAU]),
    ];
    assert_eq!(loops_and_faces(&entities), (1, 1));
}

#[test]
fn line_cuts_an_elliptical_region_into_two_regions() {
    let entities = [
        arc("half", [3.0, 2.0], [0.0, PI]),
        line("axis", [-3.0, 0.0], [3.0, 0.0]),
        line("cut", [0.0, 0.0], [0.0, 2.0]),
    ];
    // The loop walk does not split a curve, so it has the uncut region only.
    assert_eq!(loops_and_faces(&entities), (1, 2));
}

#[test]
fn elliptical_arcs_and_a_divider_that_meet_at_their_ends_form_two_loops() {
    let entities = [
        arc("first", [3.0, 2.0], [0.0, FRAC_PI_2]),
        arc("second", [3.0, 2.0], [FRAC_PI_2, PI]),
        line("left", [-3.0, 0.0], [0.0, 0.0]),
        line("right", [0.0, 0.0], [3.0, 0.0]),
        line("divider", [0.0, 0.0], [0.0, 2.0]),
    ];
    assert_eq!(loops_and_faces(&entities), (2, 2));
}

#[test]
fn elliptical_arc_that_misses_the_next_curve_bounds_no_region() {
    let entities = [
        arc("half", [3.0, 2.0], [0.0, PI]),
        line("short", [-3.0, 0.0], [2.5, 0.0]),
    ];
    assert_eq!(loops_and_faces(&entities), (0, 0));
}

fn rectangle() -> Vec<SketchEntity> {
    vec![
        line("bottom", [0.0, 0.0], [4.0, 0.0]),
        line("right", [4.0, 0.0], [4.0, 4.0]),
        line("top", [4.0, 4.0], [0.0, 4.0]),
        line("left", [0.0, 4.0], [0.0, 0.0]),
    ]
}

#[test]
fn elliptical_arc_that_crosses_a_side_keeps_the_rectangle_loop() {
    let mut entities = rectangle();
    // From above the rectangle, across its top side, to its first corner.
    entities.push(arc_about("stray", [4.0, 0.0], [4.0, 6.0], [FRAC_PI_2, PI]));
    crate::test_support::with_decode_context(|ctx| {
        let closed = closed_sketch_profiles(ctx, &sketch_id(), &entities, TOLERANCE).unwrap();
        assert_eq!(closed.profiles.len(), 1);
        assert_eq!(closed.profiles[0].len(), 4);
        assert!(closed
            .unprofiled
            .iter()
            .any(|(id, _)| *id == entity_id("stray")));
    });
}

/// A half ellipse on the bottom side of a rectangle, and a circular arc between
/// the top corners that crosses it twice.
fn crossed_by_a_circular_arc() -> Vec<SketchEntity> {
    let mut entities = rectangle();
    entities.push(arc_about("stray", [2.0, 0.0], [2.0, 3.0], [0.0, PI]));
    let dip = (7.0_f64 / 12.0).atan2(2.0);
    entities.push(entity(
        "dip",
        SketchGeometry::Curve(PlanarCurve::Arc {
            center: FinitePoint2::new(Point2::new(2.0, 4.0 + 7.0 / 12.0)).unwrap(),
            radius: PositiveLength::new(25.0 / 12.0).unwrap(),
            start: Angle::new(PI + dip).unwrap(),
            end: Angle::new(TAU - dip).unwrap(),
        }),
    ));
    entities
}

/// A half ellipse on the bottom side of a rectangle, and a spline from a top
/// corner to the right side that crosses it twice.
fn crossed_by_a_spline() -> Vec<SketchEntity> {
    let mut entities = rectangle();
    entities.push(arc_about("stray", [2.0, 0.0], [2.0, 2.0], [0.0, PI]));
    entities.push(polyline_spline(
        "spline",
        [[0.0, 4.0], [2.0, 1.0], [4.0, 3.0]],
    ));
    entities
}

/// The crossings are no end points, so an arrangement of end points alone is
/// undefined with the elliptical arc.
#[test]
fn a_curve_across_an_elliptical_arc_leaves_the_arc_out_of_an_arrangement_of_end_points() {
    for entities in [crossed_by_a_circular_arc(), crossed_by_a_spline()] {
        let work = ProfileGeometryWork::new();
        crate::test_support::with_decode_context(|ctx| {
            let faces = sketch_arrangement_faces(&sketch(), &entities, TOLERANCE, &work, ctx)
                .unwrap()
                .expect("the arrangement without the elliptical arc");
            assert_eq!(faces.len(), 2);
            assert!(faces
                .iter()
                .flat_map(|face| &face.ring.boundary)
                .all(|use_| use_.entity != entity_id("stray")));
        });
    }
}

/// The two curves part the rectangle into the part above both, the part below
/// both, the part inside both, and one part at each side.
#[test]
fn a_curve_across_an_elliptical_arc_cuts_it_at_each_crossing() {
    for entities in [crossed_by_a_circular_arc(), crossed_by_a_spline()] {
        let regions = atomic(&entities, EllipticalArcs::Edges);
        assert_eq!(regions.len(), 5);
        let around_arc = regions
            .iter()
            .filter(|(curves, _)| curves.contains(&entity_id("stray")));
        assert_eq!(around_arc.count(), 5);
        assert!(regions.iter().all(|(_, assumed)| !assumed));
    }
}

/// A circular arc that runs along the elliptical arc leaves each end with the
/// same direction and curvature, so no order of the two is certain there.
#[test]
fn an_arrangement_that_an_elliptical_arc_leaves_undefined_is_made_without_it() {
    let entities = [
        arc("elliptical", [3.0, 3.0], [0.0, PI]),
        entity(
            "circular",
            SketchGeometry::Curve(PlanarCurve::Arc {
                center: FinitePoint2::new(Point2::new(0.0, 0.0)).unwrap(),
                radius: PositiveLength::new(3.0).unwrap(),
                start: Angle::new(0.0).unwrap(),
                end: Angle::new(PI).unwrap(),
            }),
        ),
        line("axis", [-3.0, 0.0], [3.0, 0.0]),
    ];
    let half_disc = BTreeSet::from([entity_id("circular"), entity_id("axis")]);
    assert_eq!(
        atomic(&entities, EllipticalArcs::Edges),
        [(half_disc, true)]
    );
    // A pick that names the curve outside the arrangement has no region.
    let work = ProfileGeometryWork::new();
    let named = |ids: [&str; 2]| {
        let program = ids.map(entity_id);
        crate::test_support::with_decode_context(|ctx| {
            arrangement_region_matching_curve_program(
                &sketch(),
                &entities,
                &program,
                TOLERANCE,
                &work,
                ctx,
            )
        })
        .unwrap()
    };
    assert!(named(["elliptical", "axis"]).is_none());
    assert!(named(["circular", "axis"]).is_some_and(|found| found.island_absence_assumed));
}

#[test]
fn two_elliptical_arcs_along_each_other_are_one_edge() {
    let entities = [
        arc("half", [3.0, 2.0], [0.0, PI]),
        arc("copy", [3.0, 2.0], [0.0, PI]),
        line("axis", [-3.0, 0.0], [3.0, 0.0]),
    ];
    assert_eq!(loops_and_faces(&entities).1, 1);
}

#[test]
fn an_elliptical_arc_outside_the_arrangement_can_lie_in_a_region() {
    let mut entities = rectangle();
    entities.push(arc_about("dome", [2.0, 0.0], [2.0, 3.0], [0.0, PI]));
    let sides = || ["bottom", "right", "top", "left"].map(entity_id);
    let dome = entity_id("dome");
    assert_eq!(
        atomic(&entities, EllipticalArcs::Outside),
        [(BTreeSet::from(sides()), true)]
    );
    let regions = atomic(&entities, EllipticalArcs::Edges)
        .into_iter()
        .collect::<BTreeSet<_>>();
    let above = ["right", "top", "left"].map(entity_id);
    assert_eq!(
        regions,
        BTreeSet::from([
            (BTreeSet::from([entity_id("bottom"), dome.clone()]), false),
            (above.into_iter().chain([dome]).collect(), false),
        ])
    );
}

/// The three curves branch at both ends, and a branched component with a spline
/// has no profile loop.
#[test]
fn a_point_selects_the_face_between_an_elliptical_arc_and_its_axis() {
    let entities = [
        arc("half", [3.0, 2.0], [0.0, PI]),
        line("axis", [-3.0, 0.0], [3.0, 0.0]),
        polyline_spline("below", [[3.0, 0.0], [0.0, -2.0], [-3.0, 0.0]]),
    ];
    assert_eq!(loops_and_faces(&entities), (0, 2));
    let work = ProfileGeometryWork::new();
    let found = crate::test_support::with_decode_context(|ctx| {
        arrangement_region_containing_points(
            &sketch(),
            &entities,
            &[Point2::new(0.0, 1.0)],
            TOLERANCE,
            &work,
            ctx,
        )
    })
    .unwrap()
    .expect("the half ellipse");
    assert!(!found.polyline_side_assumed && !found.island_absence_assumed);
    let SketchProfileRegion::Trimmed { outer_boundary, .. } = &found.region else {
        panic!("an arrangement region: {:?}", found.region);
    };
    assert_eq!(
        outer_boundary
            .iter()
            .map(|use_| use_.entity.clone())
            .collect::<BTreeSet<_>>(),
        BTreeSet::from([entity_id("half"), entity_id("axis")])
    );
}
