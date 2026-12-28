// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::ids::{CoedgeId, EdgeId, LoopId};
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::topology::{Coedge, Sense};

use super::{junction_closure, Sampler, Traced};

fn coedge() -> Coedge {
    let id = CoedgeId::mint("test:model:coedge#0").unwrap();
    Coedge::new(
        id.clone(),
        LoopId::mint("test:model:loop#0").unwrap(),
        EdgeId::mint("test:model:edge#0").unwrap(),
        id,
        Sense::Forward,
    )
}

fn traced(coedge: &Coedge, uv: Vec<[f64; 2]>, points: Vec<Point3>) -> Traced<'_> {
    Traced {
        coedge,
        uv,
        points,
        params: Vec::new(),
        degenerate: false,
        from_pcurve: false,
        refinement_exhausted: false,
    }
}

#[test]
fn a_small_closing_gap_at_one_vertex_is_a_junction() {
    let coedge = coedge();
    let vertex = Point3::new(0.0, 0.0, 0.0);
    let loop_ = [
        traced(
            &coedge,
            vec![[0.0, 0.0], [10.0, 0.0], [10.0, 10.0]],
            vec![
                vertex,
                Point3::new(1.0, 0.0, 0.0),
                Point3::new(1.0, 1.0, 0.0),
            ],
        ),
        traced(
            &coedge,
            vec![[10.0, 10.0], [0.01, 0.0]],
            vec![Point3::new(1.0, 1.0, 0.0), vertex],
        ),
    ];
    assert_eq!(
        junction_closure(&loop_, [0.01, 0.0], 1.0, [None, None]),
        Some([0.0, 0.0])
    );
}

#[test]
fn a_closing_gap_between_two_points_is_no_junction() {
    let coedge = coedge();
    let loop_ = [traced(
        &coedge,
        vec![[0.0, 0.0], [10.0, 0.0], [0.01, 10.0]],
        vec![
            Point3::new(0.0, 0.0, 0.0),
            Point3::new(1.0, 0.0, 0.0),
            Point3::new(0.0, 0.001, 0.0),
        ],
    )];
    assert_eq!(
        junction_closure(&loop_, [0.01, 0.0], 1.0, [None, None]),
        None
    );
}

#[test]
fn a_large_closing_gap_at_one_vertex_is_no_junction() {
    let coedge = coedge();
    let vertex = Point3::new(0.0, 0.0, 0.0);
    let loop_ = [traced(
        &coedge,
        vec![[0.0, 0.0], [10.0, 0.0], [5.0, 0.0]],
        vec![vertex, Point3::new(1.0, 0.0, 0.0), vertex],
    )];
    assert_eq!(
        junction_closure(&loop_, [5.0, 0.0], 1.0, [None, None]),
        None
    );
}

#[test]
fn a_closing_gap_near_a_whole_period_at_one_vertex_is_a_wrap() {
    let coedge = coedge();
    let vertex = Point3::new(1.0, 0.0, 0.0);
    let loop_ = [traced(
        &coedge,
        vec![[0.0, 0.0], [32.0, 0.0], [63.9996, 0.0]],
        vec![vertex, Point3::new(-1.0, 0.0, 0.0), vertex],
    )];
    assert_eq!(
        junction_closure(&loop_, [63.9996, 0.0], 1.0, [Some(64.0), None]),
        Some([64.0, 0.0])
    );
}

#[track_caller]
fn bisect_unit(
    curve: &dyn Fn(f64) -> Result<Point3, crate::refusal::Refusal>,
) -> (Vec<f64>, Vec<Point3>) {
    let ir = cadmpeg_ir::CadIr::empty();
    let index = cadmpeg_ir::index::ModelIndex::new_model_only(&ir);
    let work = cadmpeg_core::decode::WorkBudget::new(1 << 20);
    let options = crate::Options::default();
    let sampler = Sampler {
        index: &index,
        work: &work,
        admission: cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
        chord: options.chord,
        angle: options.angle,
    };
    let start = curve(0.0).unwrap();
    let end = (1.0, curve(1.0).unwrap());
    let (mut params, mut points) = (vec![0.0], vec![start]);
    let mut exhausted = false;
    sampler
        .bisect(
            curve,
            (0.0, start),
            end,
            0,
            (&mut params, &mut points, &mut exhausted),
        )
        .unwrap();
    (params, points)
}

#[test]
fn the_nearest_parameter_stays_in_its_domain() {
    use cadmpeg_ir::geometry::{analytic::CircleCurve, Curve, CurveGeometry, SolvedCurveGeometry};
    use cadmpeg_ir::math::Vector3;
    let id = cadmpeg_ir::ids::CurveId::mint("test:model:curve#circle").unwrap();
    let circle = CircleCurve::try_new(
        Point3::new(0.0, 0.0, 0.0),
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(1.0, 0.0, 0.0),
        2.0,
    )
    .unwrap();
    let mut ir = cadmpeg_ir::CadIr::empty();
    ir.geometry.curves.push(Curve::new(
        id.clone(),
        CurveGeometry::Solved(SolvedCurveGeometry::Circle(circle)),
    ));
    let index = cadmpeg_ir::index::ModelIndex::new_model_only(&ir);
    let work = cadmpeg_core::decode::WorkBudget::new(1 << 20);
    let options = crate::Options::default();
    let sampler = Sampler {
        index: &index,
        work: &work,
        admission: cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
        chord: options.chord,
        angle: options.angle,
    };
    for (angle, expected) in [(1.3_f64, 1.0), (-0.3, 0.0), (0.4, 0.4)] {
        let point = Point3::new(2.0 * angle.cos(), 2.0 * angle.sin(), 0.0);
        let (nearest, _) = sampler.nearest(&id, point, [0.0, 1.0]).unwrap().unwrap();
        assert!((nearest - expected).abs() < 1.0e-7, "{angle}: {nearest}");
    }
}

#[test]
fn a_curve_piece_of_no_length_takes_no_turn_samples() {
    let noisy = |t: f64| -> Result<Point3, crate::refusal::Refusal> {
        let noise = 1e-14;
        Ok(Point3::new(
            60.0 + noise * (1000.0 * t).sin(),
            30.0 + noise * (777.0 * t).cos(),
            -60.0,
        ))
    };
    let (params, _) = bisect_unit(&noisy);
    assert_eq!(params, [0.0, 1.0]);
}

#[test]
fn a_curve_that_never_settles_stops_at_the_sample_cap() {
    let scattered = |t: f64| -> Result<Point3, crate::refusal::Refusal> {
        Ok(Point3::new(
            1000.0 * (1.0e9 * t).sin(),
            1000.0 * (7.0e8 * t).cos(),
            0.0,
        ))
    };
    let (params, points) = bisect_unit(&scattered);
    assert_eq!(params.len(), super::MAX_EDGE_SAMPLES + 1);
    assert_eq!(points.len(), params.len());
}

#[test]
fn an_unranged_edge_whose_curve_misses_its_vertices_is_refused() {
    use cadmpeg_ir::geometry::{analytic::CircleCurve, Curve, CurveGeometry, SolvedCurveGeometry};
    use cadmpeg_ir::ids::{CurveId, EdgeId, PointId, VertexId};
    use cadmpeg_ir::math::Vector3;
    use cadmpeg_ir::scalar::FinitePoint3;
    use cadmpeg_ir::topology::{Edge, EdgeCarrier, Point, Vertex};

    let mut ir = cadmpeg_ir::CadIr::empty();
    let p0 = PointId::mint("test:model:point#0").unwrap();
    let p1 = PointId::mint("test:model:point#1").unwrap();
    let v0 = VertexId::mint("test:model:vertex#0").unwrap();
    let v1 = VertexId::mint("test:model:vertex#1").unwrap();
    let curve_id = CurveId::mint("test:model:curve#shifted").unwrap();
    let edge_id = EdgeId::mint("test:model:edge#shifted").unwrap();

    // Curve shifted 100 units along +X away from both vertices.
    let circle = CircleCurve::try_new(
        Point3::new(100.0, 0.0, 0.0),
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(1.0, 0.0, 0.0),
        2.0,
    )
    .unwrap();
    ir.geometry.points.push(Point::new(
        p0.clone(),
        FinitePoint3::new(Point3::new(2.0, 0.0, 0.0)).unwrap(),
        None,
    ));
    ir.geometry.points.push(Point::new(
        p1.clone(),
        FinitePoint3::new(Point3::new(0.0, 2.0, 0.0)).unwrap(),
        None,
    ));
    ir.geometry.vertices.push(Vertex::new(v0.clone(), p0));
    ir.geometry.vertices.push(Vertex::new(v1.clone(), p1));
    ir.geometry.curves.push(Curve::new(
        curve_id.clone(),
        CurveGeometry::Solved(SolvedCurveGeometry::Circle(circle)),
    ));
    let mut edge = Edge::new(edge_id, EdgeCarrier::Curve(curve_id));
    edge.ends = Some(cadmpeg_ir::topology::EdgeEnds { start: v0, end: v1 });
    ir.geometry.edges.push(edge.clone());

    let index = cadmpeg_ir::index::ModelIndex::new_model_only(&ir);
    let work = cadmpeg_core::decode::WorkBudget::new(1 << 20);
    let options = crate::Options::default();
    let sampler = Sampler {
        index: &index,
        work: &work,
        admission: cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
        chord: options.chord,
        angle: options.angle,
    };
    let err = sampler
        .range(&edge, edge.curve().unwrap())
        .expect_err("an edge whose curve lies 100 units from its vertices must be refused");
    assert!(err.reason().contains("off its curve"), "{}", err.reason());
}

#[test]
fn a_closed_non_periodic_bspline_away_from_its_vertex_is_refused() {
    use cadmpeg_ir::geometry::nurbs::NurbsCurve;
    use cadmpeg_ir::geometry::{Curve, CurveGeometry, SolvedCurveGeometry};
    use cadmpeg_ir::ids::{CurveId, EdgeId, PointId, VertexId};
    use cadmpeg_ir::scalar::FinitePoint3;
    use cadmpeg_ir::topology::{Edge, EdgeCarrier, EdgeEnds, Point, Vertex};

    let mut ir = cadmpeg_ir::CadIr::empty();
    let p0 = PointId::mint("test:model:point#0").unwrap();
    let v0 = VertexId::mint("test:model:vertex#0").unwrap();
    let curve_id = CurveId::mint("test:model:curve#closed").unwrap();
    let edge_id = EdgeId::mint("test:model:edge#closed").unwrap();

    // Closed quadratic B-spline centered around x = 100, far from vertex at origin.
    let poles = vec![
        Point3::new(100.0, 0.0, 0.0),
        Point3::new(102.0, 2.0, 0.0),
        Point3::new(100.0, 4.0, 0.0),
        Point3::new(98.0, 2.0, 0.0),
        Point3::new(100.0, 0.0, 0.0),
    ];
    let knots = vec![0.0, 0.0, 0.0, 0.33, 0.67, 1.0, 1.0, 1.0];
    let nurbs = NurbsCurve::from_lanes(2, knots, poles, None, false).unwrap();

    ir.geometry.points.push(Point::new(
        p0.clone(),
        FinitePoint3::new(Point3::new(0.0, 0.0, 0.0)).unwrap(),
        None,
    ));
    ir.geometry.vertices.push(Vertex::new(v0.clone(), p0));
    ir.geometry.curves.push(Curve::new(
        curve_id.clone(),
        CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(nurbs)),
    ));
    let mut edge = Edge::new(edge_id, EdgeCarrier::Curve(curve_id));
    edge.ends = Some(EdgeEnds::new(v0.clone(), v0));
    ir.geometry.edges.push(edge.clone());

    let index = cadmpeg_ir::index::ModelIndex::new_model_only(&ir);
    let work = cadmpeg_core::decode::WorkBudget::new(1 << 20);
    let options = crate::Options::default();
    let sampler = Sampler {
        index: &index,
        work: &work,
        admission: cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
        chord: options.chord,
        angle: options.angle,
    };
    let err = sampler
        .range(&edge, edge.curve().unwrap())
        .expect_err("a closed B-spline 100 units from its vertex must be refused");
    assert!(err.reason().contains("off its curve"), "{}", err.reason());
}
