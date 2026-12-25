// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::geometry::analytic::{CircleCurve, EllipseCurve, LineCurve};
use crate::geometry::{CurveGeometry, PlacedCurve};
use crate::ids::{CurveId, EdgeId, VertexId};
use crate::math::Vector3;
use crate::scalar::FiniteReal;
use crate::topology::{EdgeCarrier, EdgeEnds};
use crate::transform::Transform;
use std::f64::consts::{FRAC_PI_2, FRAC_PI_4, PI};

fn curve(geometry: SolvedCurveGeometry) -> Curve {
    Curve {
        id: CurveId::mint("test:brep:curve#1").unwrap(),
        geometry: CurveGeometry::Solved(geometry),
        parameter_range: None,
        source_object: None,
    }
}

fn edge(range: Option<[f64; 2]>, ends: [&str; 2]) -> Edge {
    let [start, end] = ends.map(|end| VertexId::mint(end).unwrap());
    Edge {
        id: EdgeId::mint("test:brep:edge#1").unwrap(),
        carrier: EdgeCarrier::from_finite_parts(
            Some(CurveId::mint("test:brep:curve#1").unwrap()),
            range.map(|range| range.map(|end| FiniteReal::new(end).unwrap())),
        )
        .unwrap(),
        ends: Some(EdgeEnds::new(start, end)),
        tolerance: None,
    }
}

const OPEN: [&str; 2] = ["test:brep:vertex#1", "test:brep:vertex#2"];
const CLOSED: [&str; 2] = ["test:brep:vertex#1", "test:brep:vertex#1"];

fn circle() -> SolvedCurveGeometry {
    SolvedCurveGeometry::Circle(
        CircleCurve::try_new(
            Point3::new(1.0, 2.0, 3.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            2.0,
        )
        .unwrap(),
    )
}

#[track_caller]
fn assert_near(actual: Vector3, expected: [f64; 3]) {
    for (actual, expected) in [actual.x, actual.y, actual.z].into_iter().zip(expected) {
        assert!((actual - expected).abs() < 1e-12, "{actual} {expected}");
    }
}

#[track_caller]
fn assert_witness(witness: &Witness, point: [f64; 3], direction: [f64; 3]) {
    let stated = witness.point.expect("point").get();
    assert_near(Vector3::new(stated.x, stated.y, stated.z), point);
    assert_near(witness.direction.expect("direction").into(), direction);
}

#[test]
fn an_arc_is_described_by_its_own_middle() {
    let range = Some([FRAC_PI_2, PI]);
    let witness = Witness::of_edge(&edge(range, OPEN), Some(&curve(circle())), None).unwrap();
    let half = FRAC_PI_4.sin();
    assert_witness(
        &witness,
        [1.0 - 2.0 * half, 2.0 + 2.0 * half, 3.0],
        [-half, -half, 0.0],
    );
}

#[test]
fn an_arc_of_an_ellipse_is_described_by_a_point_of_the_ellipse() {
    let ellipse = SolvedCurveGeometry::Ellipse(
        EllipseCurve::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            3.0,
            1.0,
        )
        .unwrap(),
    );
    let range = Some([0.0, PI]);
    let witness = Witness::of_edge(&edge(range, OPEN), Some(&curve(ellipse)), None).unwrap();
    assert_witness(&witness, [0.0, 1.0, 0.0], [-1.0, 0.0, 0.0]);
}

#[test]
fn a_closed_edge_without_an_interval_runs_once_around_its_curve() {
    let witness = Witness::of_edge(&edge(None, CLOSED), Some(&curve(circle())), None).unwrap();
    assert_witness(&witness, [-1.0, 2.0, 3.0], [0.0, -1.0, 0.0]);
}

#[test]
fn an_open_edge_without_an_interval_has_a_middle_only_on_a_line() {
    let ends = [Point3::new(0.0, 5.0, 0.0), Point3::new(0.0, 1.0, 0.0)]
        .map(|end| FinitePoint3::new(end).unwrap());
    let arc = Witness::of_edge(&edge(None, OPEN), Some(&curve(circle())), Some(ends)).unwrap();
    assert_eq!((arc.point, arc.direction), (None, None));
    assert_eq!(arc.endpoints, Some(ends));

    let turned = PlacedCurve::try_new(
        Box::new(SolvedCurveGeometry::Line(LineCurve::new(
            FinitePoint3::ZERO,
            UnitVector3::X_AXIS,
        ))),
        Transform::affine([
            [0.0, -1.0, 0.0, 0.0],
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
        ])
        .unwrap(),
    )
    .unwrap();
    let line = curve(SolvedCurveGeometry::Transformed(turned));
    let witness = Witness::of_edge(&edge(None, OPEN), Some(&line), Some(ends)).unwrap();
    assert_witness(&witness, [0.0, 3.0, 0.0], [0.0, 1.0, 0.0]);
}

#[test]
fn a_reversed_plane_face_states_its_outward_normal_in_the_placed_position() {
    use crate::geometry::analytic::PlaneSurface;
    use crate::geometry::PlacedSurface;
    use crate::ids::{FaceId, ShellId, SurfaceId};
    use crate::topology::FaceLoops;

    let plane = SolvedSurfaceGeometry::Plane(
        PlaneSurface::try_new(
            Point3::new(1.0, 2.0, 3.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .unwrap(),
    );
    let placed = SolvedSurfaceGeometry::Transformed(
        PlacedSurface::try_new(
            Box::new(plane),
            Transform::affine([
                [1.0, 0.0, 0.0, 0.0],
                [0.0, 1.0, 0.0, 0.0],
                [0.0, 0.0, 1.0, 4.0],
            ])
            .unwrap(),
        )
        .unwrap(),
    );
    let face = Face {
        id: FaceId::mint("test:brep:face#1").unwrap(),
        shell: ShellId::mint("test:brep:shell#1").unwrap(),
        surface: SurfaceId::mint("test:brep:surface#1").unwrap(),
        sense: Sense::Reversed,
        loops: FaceLoops::Unspecified { loops: Vec::new() },
        name: None,
        color: None,
        tolerance: None,
    };
    let witness = Witness::of_face(&face, &SurfaceGeometry::Solved(placed));
    assert_witness(&witness, [1.0, 2.0, 7.0], [0.0, 0.0, -1.0]);
    assert!(matches!(&witness.surface, Some(InlineSurface::Plane(_))));
}
