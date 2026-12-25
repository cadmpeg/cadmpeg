// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::ids::{CoedgeId, EdgeId, LoopId};
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::topology::{Coedge, Sense};

use super::{along_one_parameter, junction_closure, Sampler, Traced};

fn coedge() -> Coedge {
    let id = CoedgeId::mint("test:model:coedge#0").unwrap();
    Coedge {
        id: id.clone(),
        owner_loop: LoopId::mint("test:model:loop#0").unwrap(),
        edge: EdgeId::mint("test:model:edge#0").unwrap(),
        radial_next: id,
        sense: Sense::Forward,
        pcurves: Vec::new(),
        use_curve: None,
    }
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

#[test]
fn a_displacement_with_a_small_across_residual_runs_along_one_parameter() {
    assert!(along_one_parameter([0.0, 0.5]));
    assert!(along_one_parameter([5e-7, 0.5]));
    assert!(along_one_parameter([-0.5, 5e-7]));
}

#[test]
fn a_displacement_across_both_parameters_runs_along_neither() {
    assert!(!along_one_parameter([0.03, -0.05]));
    assert!(!along_one_parameter([0.0, 0.0]));
}

/// Bisect `curve` over `[0, 1]` under the default options, and give the
/// parameters and points of the samples.
#[track_caller]
fn bisect_unit(
    curve: &dyn Fn(f64) -> Result<Point3, crate::face::Refusal>,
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
    ir.geometry.curves.push(Curve {
        id: id.clone(),
        geometry: CurveGeometry::Solved(SolvedCurveGeometry::Circle(circle)),
        source_object: None,
        parameter_range: None,
    });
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
        let nearest = sampler.nearest(&id, point, [0.0, 1.0]).unwrap().unwrap();
        assert!((nearest - expected).abs() < 1.0e-7, "{angle}: {nearest}");
    }
}

#[test]
fn a_curve_piece_of_no_length_takes_no_turn_samples() {
    // Points of a piece whose poles coincide differ by rounding noise only,
    // in directions that change from one parameter to the next.
    let noisy = |t: f64| -> Result<Point3, crate::face::Refusal> {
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
    // Neighbouring samples lie far apart at every step of the bisection.
    let scattered = |t: f64| -> Result<Point3, crate::face::Refusal> {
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
fn a_circle_uses_the_tighter_of_turn_and_sag() {
    use std::f64::consts::{FRAC_PI_2, PI, TAU};
    assert_eq!(super::circle_segments(1.0, TAU, 0.1, 0.3), Some(32));
    assert_eq!(super::circle_segments(1.0, -TAU, 0.01, 0.3), Some(32));
    assert_eq!(super::circle_segments(100.0, TAU, 0.01, 0.3), Some(256));
    // Half and quarter arcs keep the directions of the whole circle.
    assert_eq!(super::circle_segments(1.0, PI, 0.1, 0.3), Some(16));
    assert_eq!(super::circle_segments(2.0, FRAC_PI_2, 0.1, 0.3), Some(8));
    assert_eq!(super::circle_segments(1.0, 1.4, 0.1, 0.3), Some(8));
}
