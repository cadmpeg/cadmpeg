// SPDX-License-Identifier: Apache-2.0
use super::{conic_points, envelope, torus_box};
use cadmpeg_ir::math::{Point3, Vector3};
use std::f64::consts::PI;

const TOLERANCE: f64 = 1.0e-12;

fn rational_edge_bound(
    weight: f64,
    range: Option<[f64; 2]>,
) -> Option<cadmpeg_f3d_native::history_records::AsmHistoricalEnvelope> {
    use cadmpeg_ir::geometry::nurbs::{NurbsCurve, NurbsPoles3, WeightedPole3};
    use cadmpeg_ir::geometry::{Curve, CurveGeometry, SolvedCurveGeometry};
    use cadmpeg_ir::ids::{CurveId, EdgeId};
    use cadmpeg_ir::scalar::NonZeroReal;
    use cadmpeg_ir::topology::{Edge, EdgeCarrier};

    let points = [
        (Point3::new(0.0, 0.0, 0.0), 1.0),
        (Point3::new(2.0, 3.0, 1.0), weight),
        (Point3::new(4.0, 0.0, 0.0), 2.0),
    ]
    .into_iter()
    .map(|(point, weight)| WeightedPole3 {
        point,
        weight: NonZeroReal::new(weight).unwrap(),
    })
    .collect();
    let nurbs = NurbsCurve::new(
        2,
        vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
        NurbsPoles3::Rational { points },
        false,
    )
    .unwrap();
    let curve = Curve::new(
        CurveId::mint("test:brep:curve#2").unwrap(),
        CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(nurbs)),
    );
    let edge = Edge::new(
        EdgeId::mint("test:brep:edge#1").unwrap(),
        EdgeCarrier::new(Some(curve.id.clone()), range).unwrap(),
    );
    let curves = super::FastMap::from_iter([(&curve.id, Some(&curve))]);
    super::edge_envelope(&edge, &curves, &mut super::FastMap::default(), None)
}

#[test]
fn a_positive_weight_nurbs_is_bounded_by_its_control_hull() {
    let bound = rational_edge_bound(3.0, Some([0.0, 1.0])).unwrap();
    assert_eq!(bound.low, Point3::new(0.0, 0.0, 0.0));
    assert_eq!(bound.high, Point3::new(4.0, 3.0, 1.0));
}

#[test]
fn a_signed_weight_or_extrapolated_nurbs_has_no_hull_certificate() {
    assert!(rational_edge_bound(-1.0, Some([0.0, 1.0])).is_none());
    assert!(rational_edge_bound(1.0, Some([-0.1, 1.0])).is_none());
    assert!(rational_edge_bound(1.0, None).is_none());
}

#[test]
fn circular_envelope_contains_interior_coordinate_extrema() {
    let bounds = envelope(
        1,
        conic_points(
            Point3::new(2.0, 3.0, 4.0),
            Vector3::new(5.0, 0.0, 0.0),
            Vector3::new(0.0, 5.0, 0.0),
            [0.25 * PI, 1.75 * PI],
            false,
        ),
    )
    .unwrap();
    assert!((bounds.low.x + 3.0).abs() <= TOLERANCE);
    assert!((bounds.low.y + 2.0).abs() <= TOLERANCE);
    assert!((bounds.high.y - 8.0).abs() <= TOLERANCE);
    assert_eq!(bounds.low.z, 4.0);
    assert_eq!(bounds.high.z, 4.0);
}

#[test]
fn hyperbolic_envelope_contains_its_interior_minimum() {
    let bounds = envelope(
        2,
        conic_points(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(2.0, 0.0, 0.0),
            Vector3::new(0.0, 1.0, 0.0),
            [-1.0, 1.0],
            true,
        ),
    )
    .unwrap();
    assert!((bounds.low.x - 2.0).abs() <= TOLERANCE);
    assert!((bounds.high.x - 2.0 * 1.0_f64.cosh()).abs() <= TOLERANCE);
    assert!((bounds.low.y + 1.0_f64.sinh()).abs() <= TOLERANCE);
}

#[test]
fn a_large_circular_parameter_uses_the_full_carrier_bound() {
    let bounds = envelope(
        6,
        conic_points(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(2.0, 0.0, 0.0),
            Vector3::new(0.0, 3.0, 0.0),
            [1.0e30, 1.0e30],
            false,
        ),
    )
    .unwrap();
    assert_eq!(bounds.low, Point3::new(-2.0, -3.0, 0.0));
    assert_eq!(bounds.high, Point3::new(2.0, 3.0, 0.0));
}

#[test]
fn an_unwrapped_circular_interval_keeps_its_partial_arc_bound() {
    let phase = 8.0 * PI;
    let bounds = envelope(
        7,
        conic_points(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(1.0, 0.0, 0.0),
            Vector3::new(0.0, 1.0, 0.0),
            [phase - PI / 6.0, phase + PI / 6.0],
            false,
        ),
    )
    .unwrap();
    assert!((bounds.low.x - 3.0_f64.sqrt() / 2.0).abs() <= TOLERANCE);
    assert!((bounds.high.x - 1.0).abs() <= TOLERANCE);
    assert!((bounds.low.y + 0.5).abs() <= TOLERANCE);
    assert!((bounds.high.y - 0.5).abs() <= TOLERANCE);
}

fn widening_cone() -> cadmpeg_ir::geometry::analytic::ConeSurface {
    cadmpeg_ir::geometry::analytic::ConeSurface::try_new(
        Point3::new(0.0, 0.0, 0.0),
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(1.0, 0.0, 0.0),
        1.0,
        1.0,
        PI / 4.0,
    )
    .unwrap()
}

#[test]
fn a_cone_envelope_includes_an_enclosed_pole() {
    let cone = widening_cone();
    let boundary = envelope(
        4,
        [Point3::new(-1.0, -1.0, 0.0), Point3::new(1.0, 1.0, 0.0)],
    )
    .unwrap();
    let bounds = super::cone_envelope(boundary, &cone).unwrap();
    assert!((bounds.low.z + 1.0).abs() <= TOLERANCE);
    assert_eq!(bounds.high.z, 0.0);
}

#[test]
fn a_cone_patch_in_one_radial_half_plane_excludes_the_pole() {
    let cone = widening_cone();
    let boundary = envelope(5, [Point3::new(0.5, 0.0, 0.0), Point3::new(1.0, 1.0, 1.0)]).unwrap();
    assert_eq!(
        super::cone_envelope(boundary.clone(), &cone),
        Some(boundary)
    );
}

#[test]
fn the_box_of_a_torus_reaches_its_tube_radius_along_its_axis() {
    let torus = |axis: Vector3, reference: Vector3| {
        cadmpeg_ir::geometry::analytic::TorusSurface::try_new(
            Point3::new(1.0, 2.0, 3.0),
            axis,
            reference,
            12.0,
            -3.0,
        )
        .unwrap()
    };
    let level = torus(Vector3::new(0.0, 0.0, 1.0), Vector3::new(1.0, 0.0, 0.0));
    let slanted = torus(Vector3::new(0.6, 0.0, 0.8), Vector3::new(0.0, 1.0, 0.0));
    for (torus, [x, y, z]) in [(level, [15.0, 15.0, 3.0]), (slanted, [12.6, 15.0, 10.2])] {
        let [low, high] = torus_box(&torus);
        for (actual, expected) in [
            (low.x, 1.0 - x),
            (low.y, 2.0 - y),
            (low.z, 3.0 - z),
            (high.x, 1.0 + x),
            (high.y, 2.0 + y),
            (high.z, 3.0 + z),
        ] {
            assert!(
                (actual - expected).abs() <= TOLERANCE,
                "{actual} {expected}"
            );
        }
    }
}

/// The top face of a cube of 10 mm at the origin, as the only face of its body.
fn top_face() -> cadmpeg_asm::brep::AsmBrep {
    let cube = cadmpeg_ir::examples::unit_cube().unwrap().geometry;
    let is_top = |face: &&cadmpeg_ir::topology::Face| face.id.as_str().ends_with("#top");
    let mut face = cube.faces.iter().find(is_top).unwrap().clone();
    face.id = cadmpeg_ir::ids::FaceId::mint("test:brep:face#30").unwrap();
    cadmpeg_asm::brep::AsmBrep {
        faces: vec![face],
        loops: cube.loops,
        coedges: cube.coedges,
        edges: cube.edges,
        vertices: cube.vertices,
        points: cube.points,
        surfaces: cube.surfaces,
        curves: cube.curves,
        ..Default::default()
    }
}

fn face_box(brep: &cadmpeg_asm::brep::AsmBrep) -> Option<[Point3; 2]> {
    let (faces, _) = super::derive(brep);
    faces.first().map(|bounds| [bounds.low, bounds.high])
}

#[test]
fn a_face_on_a_nurbs_surface_lies_in_the_box_of_its_poles() {
    use cadmpeg_ir::geometry::legacy_cache::FitTolerance;
    use cadmpeg_ir::geometry::nurbs::{NurbsPoleGrid, NurbsSurface, NurbsSurfaceAxis};
    use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};

    let boxed = |weights: Option<Vec<Vec<f64>>>, fit: Option<f64>| {
        let mut brep = top_face();
        let poles = NurbsPoleGrid::from_lanes(
            vec![
                vec![Point3::new(0.0, 0.0, 10.0), Point3::new(0.0, 10.0, 10.0)],
                vec![Point3::new(10.0, 0.0, 10.0), Point3::new(10.0, 10.0, 14.0)],
            ],
            weights,
        )
        .unwrap();
        let axis = || NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false);
        let mut nurbs = NurbsSurface::new(axis(), axis(), poles, false).unwrap();
        nurbs.set_cache_fit_tolerance(fit.map(|fit| FitTolerance::try_new(fit).unwrap()));
        let id = brep.faces[0].surface.clone();
        let surface = brep.surfaces.iter_mut().find(|row| row.id == id).unwrap();
        surface.geometry = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(nurbs));
        face_box(&brep)
    };
    let corners = |low: [f64; 3], high: [f64; 3]| Some([low.into(), high.into()]);
    assert_eq!(
        boxed(None, None),
        corners([0.0, 0.0, 10.0], [10.0, 10.0, 14.0])
    );
    assert_eq!(
        boxed(None, Some(0.5)),
        corners([-0.5, -0.5, 9.5], [10.5, 10.5, 14.5])
    );
    assert_eq!(
        boxed(Some(vec![vec![1.0, 1.0], vec![1.0, -1.0]]), None),
        None
    );
}

#[test]
fn a_face_holds_the_own_curve_of_a_tolerant_coedge() {
    use cadmpeg_ir::geometry::analytic::LineCurve;
    use cadmpeg_ir::geometry::{Curve, CurveGeometry, SolvedCurveGeometry};
    use cadmpeg_ir::scalar::ParameterInterval;
    use cadmpeg_ir::topology::CoedgeUseCurve;

    let mut brep = top_face();
    let curve = cadmpeg_ir::ids::CurveId::mint("test:brep:curve#40").unwrap();
    let line = LineCurve::try_new(Point3::new(1.0, -2.0, 10.0), Vector3::new(1.0, 0.0, 0.0));
    let owner = brep.faces[0].loops.stated().next().unwrap().clone();
    let coedge = brep.coedges.iter_mut().find(|row| row.owner_loop == owner);
    coedge.unwrap().use_curve = Some(CoedgeUseCurve {
        curve: curve.clone(),
        parameter_range: ParameterInterval::new([2.0, 11.0]).unwrap(),
    });
    assert_eq!(face_box(&brep), None);
    brep.curves.push(Curve::new(
        curve,
        CurveGeometry::Solved(SolvedCurveGeometry::Line(line.unwrap())),
    ));
    assert_eq!(
        face_box(&brep),
        Some([Point3::new(0.0, -2.0, 10.0), Point3::new(12.0, 10.0, 10.0)])
    );
}

/// The top face of a cube, moved to the torus with the given radii about the
/// model z axis. It covers half a turn on the side of negative y, on the inner
/// and lower quarter of the tube.
fn torus_face(sense: cadmpeg_ir::topology::Sense) -> cadmpeg_asm::brep::AsmBrep {
    use cadmpeg_ir::geometry::analytic::{CircleCurve, TorusSurface};
    use cadmpeg_ir::geometry::{
        CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry,
    };
    use cadmpeg_ir::scalar::{FinitePoint3, ParameterInterval};
    use cadmpeg_ir::topology::Sense;

    let [x, z] = [Vector3::new(1.0, 0.0, 0.0), Vector3::new(0.0, 0.0, 1.0)];
    let y = Vector3::new(0.0, 1.0, 0.0);
    // The corners in the order of the loop, and the circle from each to the
    // next: its center, its middle direction, its direction there, its radius
    // and half of its sweep.
    let corners = [
        [-4.0, 0.0, 0.0],
        [4.0, 0.0, 0.0],
        [6.0, 0.0, -2.0],
        [-6.0, 0.0, -2.0],
    ]
    .map(Point3::from);
    let half = std::f64::consts::FRAC_1_SQRT_2;
    let down = |side: f64| Vector3::new(side * half, 0.0, half).scale(-1.0);
    let arcs = [
        (Point3::new(0.0, 0.0, 0.0), y.scale(-1.0), x, 4.0, 0.5 * PI),
        (
            Point3::new(6.0, 0.0, 0.0),
            down(1.0),
            Vector3::new(half, 0.0, -half),
            2.0,
            0.25 * PI,
        ),
        (
            Point3::new(0.0, 0.0, -2.0),
            y.scale(-1.0),
            x.scale(-1.0),
            6.0,
            0.5 * PI,
        ),
        (
            Point3::new(-6.0, 0.0, 0.0),
            down(-1.0),
            Vector3::new(half, 0.0, half),
            2.0,
            0.25 * PI,
        ),
    ];

    let mut geometry = cadmpeg_ir::examples::unit_cube().unwrap().geometry;
    let mut face = geometry
        .faces
        .iter()
        .find(|face| face.id.as_str().ends_with("#top"))
        .unwrap()
        .clone();
    face.id = cadmpeg_ir::ids::FaceId::mint("test:brep:face#30").unwrap();
    face.sense = sense;
    let owner = face.loops.boundary().unwrap().to_vec().remove(0);
    let ring = (geometry.loops.iter().find(|row| row.id == owner).unwrap())
        .coedges()
        .to_vec();
    for (index, (coedge, (center, middle, along, radius, half))) in
        ring.iter().zip(arcs).enumerate()
    {
        let coedge = geometry
            .coedges
            .iter()
            .find(|row| &row.id == coedge)
            .unwrap();
        let edge = geometry
            .edges
            .iter_mut()
            .find(|row| row.id == coedge.edge)
            .unwrap();
        let along = match coedge.sense {
            Sense::Forward => along,
            Sense::Reversed => along.scale(-1.0),
        };
        let circle = CircleCurve::try_new(center, middle.cross(along), middle, radius).unwrap();
        let (first, _) = edge.ends.as_ref().unwrap().along(coedge.sense);
        let vertex = (geometry.vertices.iter())
            .find(|row| &row.id == first)
            .unwrap();
        let point = (geometry.points.iter_mut())
            .find(|row| row.id == vertex.point)
            .unwrap();
        point.set_position(FinitePoint3::new(corners[index]).unwrap());
        let curve = (geometry.curves.iter_mut())
            .find(|row| Some(&row.id) == edge.curve())
            .unwrap();
        curve.geometry = CurveGeometry::Solved(SolvedCurveGeometry::Circle(circle));
        edge.set_param_range(Some(ParameterInterval::new([-half, half]).unwrap()));
    }
    let torus = TorusSurface::try_new(Point3::new(0.0, 0.0, 0.0), z, x, 6.0, 2.0).unwrap();
    let surface = (geometry.surfaces.iter_mut())
        .find(|row| row.id == face.surface)
        .unwrap();
    surface.geometry = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Torus(torus));
    cadmpeg_asm::brep::AsmBrep {
        faces: vec![face],
        loops: geometry.loops,
        coedges: geometry.coedges,
        edges: geometry.edges,
        vertices: geometry.vertices,
        points: geometry.points,
        surfaces: geometry.surfaces,
        curves: geometry.curves,
        ..Default::default()
    }
}

#[test]
fn a_torus_patch_is_bounded_by_its_sides_and_the_rest_of_the_torus_by_the_whole() {
    use cadmpeg_ir::topology::Sense;

    for (sense, low, high) in [
        (Sense::Forward, [-6.0, -6.0, -2.0], [6.0, 0.0, 0.0]),
        (Sense::Reversed, [-8.0, -8.0, -2.0], [8.0, 8.0, 2.0]),
    ] {
        let (faces, _) = super::derive(&torus_face(sense));
        let [bounds] = faces.as_slice() else {
            panic!("one face");
        };
        for (actual, expected) in [(bounds.low, low), (bounds.high, high)] {
            assert!(
                actual.distance(Point3::from(expected)) <= 1.0e-9,
                "{sense:?} {actual:?}"
            );
        }
    }
}
