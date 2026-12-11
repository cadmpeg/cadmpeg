// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry};
use cadmpeg_ir::math::Point3;

fn unit_circle() -> CurveGeometry {
    CurveGeometry::Solved(SolvedCurveGeometry::Circle(
        cadmpeg_ir::geometry::analytic::CircleCurve::try_new(
            Point3::new(0.0, 0.0, 0.0),
            cadmpeg_ir::math::Vector3::new(0.0, 0.0, 1.0),
            cadmpeg_ir::math::Vector3::new(1.0, 0.0, 0.0),
            1.0,
        )
        .expect("circle frame"),
    ))
}

#[test]
fn a_compact_circle_edge_takes_its_range_from_its_vertices_and_marker() {
    use std::f64::consts::{FRAC_PI_2, TAU};

    let circle = unit_circle();
    let bound = [crate::xt::emitted::project::LINEAR_RESOLUTION_MM; 2];
    let quarter = [Point3::new(1.0, 0.0, 0.0), Point3::new(0.0, 1.0, 0.0)];
    // Along: from θ(start) = 0 forward to θ(end) = π/2.
    assert_eq!(
        crate::xt::emitted::project::conic_edge_range(&circle, false, quarter, bound, false),
        Some(([0.0, FRAC_PI_2], false))
    );
    // Against: from θ(end) = π/2 forward to θ(start) + 2π, and the edge reverses.
    assert_eq!(
        crate::xt::emitted::project::conic_edge_range(&circle, true, quarter, bound, false),
        Some(([FRAC_PI_2, TAU], true))
    );
    // A closed edge spans one turn from its vertex at θ = 3π/2.
    let seam = Point3::new(0.0, -1.0, 0.0);
    let (range, reversed) =
        crate::xt::emitted::project::conic_edge_range(&circle, false, [seam, seam], bound, true)
            .expect("closed range");
    assert!(!reversed);
    assert!((range[0] - 3.0 * FRAC_PI_2).abs() < 1e-12);
    assert!((range[1] - range[0] - TAU).abs() < 1e-12);
    // The marker selects the direction of a closed edge.
    let (_, reversed) =
        crate::xt::emitted::project::conic_edge_range(&circle, true, [seam, seam], bound, true)
            .expect("closed range");
    assert!(reversed);
    // An open edge whose two vertices coincide has no range.
    assert_eq!(
        crate::xt::emitted::project::conic_edge_range(&circle, false, [seam, seam], bound, false),
        None
    );
}

#[test]
fn a_tolerant_vertex_bounds_a_conic_within_its_tolerance() {
    let circle = unit_circle();
    // The end vertex is 0.002 mm off the circle's plane, inside a stored
    // 0.0035 mm tolerance; the arc is the quarter turn between.
    let endpoints = [Point3::new(1.0, 0.0, 0.0), Point3::new(0.0, 1.0, 0.002)];
    let exact = crate::xt::emitted::project::LINEAR_RESOLUTION_MM;
    assert_eq!(
        crate::xt::emitted::project::conic_edge_range(&circle, false, endpoints, [exact; 2], false),
        None
    );
    let (range, reversed) = crate::xt::emitted::project::conic_edge_range(
        &circle,
        false,
        endpoints,
        [exact, 0.0035],
        false,
    )
    .unwrap();
    assert!(!reversed);
    assert!(range[0].abs() < 1e-12);
    assert!((range[1] - std::f64::consts::FRAC_PI_2).abs() < 1e-12);
}

#[test]
fn a_carrier_angle_is_the_parametric_angle_in_a_whole_turn() {
    use std::f64::consts::FRAC_PI_4;

    let ellipse = CurveGeometry::Solved(SolvedCurveGeometry::Ellipse(
        cadmpeg_ir::geometry::analytic::EllipseCurve::try_new(
            Point3::new(0.0, 0.0, 0.0),
            cadmpeg_ir::math::Vector3::new(0.0, 0.0, 1.0),
            cadmpeg_ir::math::Vector3::new(1.0, 0.0, 0.0),
            2.0,
            1.0,
        )
        .expect("ellipse frame"),
    ));
    // (2 cos t, sin t) at t = π/4; its polar angle is atan(1/2).
    let point = Point3::new(2.0_f64.sqrt(), 0.5_f64.sqrt(), 0.0);
    let angle =
        crate::xt::emitted::project::carrier_angle(&ellipse, point, 1e-12).expect("on the ellipse");
    assert!((angle - FRAC_PI_4).abs() < 1e-12);
    // Below the reference direction the angle is in [π, 2π).
    let below = crate::xt::emitted::project::carrier_angle(
        &unit_circle(),
        Point3::new(0.0, -1.0, 0.0),
        1e-12,
    )
    .expect("on the circle");
    assert!((below - 3.0 * std::f64::consts::FRAC_PI_2).abs() < 1e-12);
    // The centre has no angle.
    assert_eq!(
        crate::xt::emitted::project::carrier_angle(
            &unit_circle(),
            Point3::new(0.0, 0.0, 0.0),
            f64::INFINITY
        ),
        None
    );
}

#[test]
fn a_full_turn_edge_range_starts_at_its_vertex() {
    use cadmpeg_ir::ids::{CurveId, EdgeId, PointId, VertexId};
    use cadmpeg_ir::topology::{Edge, Point, Vertex};

    let curve_id = CurveId::mint("test:model:curve#circle").expect("curve id");
    let curves = [cadmpeg_ir::geometry::Curve {
        parameter_range: None,
        id: curve_id.clone(),
        geometry: unit_circle(),
        source_object: None,
    }];
    let point_id = PointId::mint("test:model:point#seam").expect("point id");
    let point_at = |position: Point3| {
        [Point::new(
            point_id.clone(),
            cadmpeg_ir::units::FinitePoint3::new(position).expect("finite point"),
            None,
        )]
    };
    let vertex_id = VertexId::mint("test:model:vertex#seam").expect("vertex id");
    let vertices = [Vertex {
        id: vertex_id.clone(),
        point: point_id.clone(),
        tolerance: None,
    }];
    let edge_id = EdgeId::mint("test:model:edge#circle").expect("edge id");
    // A sentinel closed circle starts at its reference direction; its vertex
    // has since moved to θ = 3π/2.
    let mut edges = [Edge {
        id: edge_id.clone(),
        carrier: cadmpeg_ir::topology::EdgeCarrier::new(
            Some(curve_id),
            Some([0.0, std::f64::consts::TAU]),
        )
        .expect("edge carrier"),
        ends: Some(cadmpeg_ir::topology::EdgeEnds::new(
            vertex_id.clone(),
            vertex_id,
        )),
        tolerance: None,
    }];
    let points = point_at(Point3::new(0.0, -1.0, 0.0));
    let phased = crate::xt::emitted::project::phase_full_turn_edge_ranges(
        &vertices, &points, &curves, &edges,
    );
    assert_eq!(phased.derived, std::slice::from_ref(&edge_id));
    let [(moved, carrier)] = <[_; 1]>::try_from(phased.moved).expect("one moved edge");
    assert_eq!(moved, edge_id);
    edges[0].carrier = carrier;
    let [start, end] = edges[0]
        .param_range()
        .expect("the edge keeps its range")
        .get();
    assert!((start - 3.0 * std::f64::consts::FRAC_PI_2).abs() < 1.0e-12);
    assert!((end - start - std::f64::consts::TAU).abs() < 1.0e-12);
    // A range that starts at its vertex stays as stored.
    let phased = crate::xt::emitted::project::phase_full_turn_edge_ranges(
        &vertices, &points, &curves, &edges,
    );
    assert!(phased.moved.is_empty());
    assert!(phased.derived.is_empty());
    // A vertex off the circle does not phase the range.
    let phased = crate::xt::emitted::project::phase_full_turn_edge_ranges(
        &vertices,
        &point_at(Point3::new(1.0, 1.0, 0.0)),
        &curves,
        &edges,
    );
    assert!(phased.moved.is_empty());
    let [moved, _] = edges[0].param_range().expect("range").get();
    assert!((moved - start).abs() < 1.0e-12);
}
