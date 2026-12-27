// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::writer::Ref;
use cadmpeg_ir::eval::{self, admission::EvaluationAdmission};
use cadmpeg_ir::geometry::{nurbs::NurbsCurve, pcurve::PcurveNurbs};
use cadmpeg_ir::math::{Point2, Point3};

fn direction<'a>(
    poles: &'a [(Point3, f64)],
    knots: &'a [f64],
    degree: usize,
    periodic: bool,
    tolerance: f64,
) -> Direction<'a, impl Fn(usize, usize) -> (Point3, f64) + 'a> {
    Direction {
        knots,
        degree,
        periodic,
        rows: poles.len(),
        across: 1,
        tolerance,
        pole: |row: usize, _: usize| poles[row],
    }
}

fn curve_joins(poles: &[(Point3, f64)], knots: &[f64], degree: usize) -> Option<Joined> {
    direction(poles, knots, degree, false, 1.0e-3).joined()
}

fn quintic_spans() -> (Vec<Point3>, Vec<Ref>, Vec<f64>) {
    let limits = [-2.0_f64, 0.0, 3.0, 7.0];
    let mut points = Vec::new();
    let mut references = Vec::new();
    for pair in limits.windows(2) {
        let a = pair[0];
        let h = pair[1] - a;
        for i in 0..=5 {
            let i = f64::from(i);
            let point = if i == 0.0 || i == 5.0 {
                let t = if i == 0.0 { pair[0] } else { pair[1] };
                Point3::new(t, t * t, 0.0)
            } else {
                Point3::new(
                    a + h * i / 5.0,
                    a * a + 2.0 * a * h * i / 5.0 + h * h * i * (i - 1.0) / 20.0,
                    0.0,
                )
            };
            let index = match points.iter().position(|p| *p == point) {
                Some(index) => index,
                None => {
                    let index = points.len();
                    points.push(point);
                    index
                }
            };
            references.push(Ref(u64::try_from(index).expect("fixture index")));
        }
    }
    let knots = limits.into_iter().flat_map(|t| [t; 6]).collect();
    (points, references, knots)
}

fn poles(points: &[Point3], references: &[Ref]) -> Vec<Point3> {
    references
        .iter()
        .map(|r| points[usize::try_from(r.0).expect("fixture index")])
        .collect()
}

#[test]
fn coincident_quintic_joins_preserve_polynomial_and_rational_parameterization() {
    let (points, references, knots) = quintic_spans();
    for rational in [false, true] {
        let weights = rational.then(|| {
            references
                .iter()
                .map(|r| 1.0 + f64::from(u32::try_from(r.0 % 3).expect("small residue")) / 4.0)
                .collect::<Vec<_>>()
        });
        let source = poles(&points, &references);
        let original =
            NurbsCurve::from_lanes(5, knots.clone(), source.clone(), weights.clone(), false)
                .expect("piecewise quintic source");
        let weighted: Vec<_> = original.weighted_poles().collect();
        let written = curve_joins(&weighted, &knots, 5).expect("the pieces meet");
        assert_eq!(written.knots, [-2.0, 0.0, 3.0, 7.0]);
        assert_eq!(written.multiplicities, [6, 5, 5, 6]);
        assert_eq!(written.poles.len(), 16);
        let values = written.knots;
        let joined_knots: Vec<f64> = values
            .iter()
            .zip(&written.multiplicities)
            .flat_map(|(&t, &count)| std::iter::repeat_n(t, count))
            .collect();
        let stated = |&(pole, factor): &(usize, f64)| (source[pole], weighted[pole].1 * factor);
        let (points, stated_weights): (Vec<_>, Vec<_>) = written.poles.iter().map(stated).unzip();
        let joined = NurbsCurve::from_lanes(
            5,
            joined_knots,
            points,
            weights.map(|_| stated_weights),
            false,
        )
        .expect("C0 quintic joins");
        for t in values
            .into_iter()
            .chain((0..=180).map(|i| -2.0 + f64::from(i) / 20.0))
        {
            let before =
                eval::decode::nurbs_curve_point_at(EvaluationAdmission::Standard, &original, t)
                    .expect("source point")
                    .get();
            let after =
                eval::decode::nurbs_curve_point_at(EvaluationAdmission::Standard, &joined, t)
                    .expect("joined point")
                    .get();
            assert!(before.distance(after) < 1.0e-11);
            if !rational {
                assert!(after.distance(Point3::new(t, t * t, 0.0)) < 1.0e-11);
            }
        }
    }
}

#[test]
fn three_dimensional_curves_and_pcurves_emit_shared_join_poles() {
    let (points, references, knots) = quintic_spans();
    let points = poles(&points, &references);
    let curve = NurbsCurve::from_lanes(5, knots.clone(), points.clone(), None, false)
        .expect("source curve");
    let pcurve = PcurveNurbs::from_lanes(
        5,
        knots,
        points.iter().map(|p| Point2::new(p.x, p.y)).collect(),
        None,
        false,
    )
    .expect("source pcurve");
    let mut emitter = crate::writer::Emitter::new();
    super::super::nurbs_curve(&mut emitter, &curve).expect("curve export");
    super::super::pcurve(
        &mut emitter,
        &super::super::PcurveGeometry::Nurbs { nurbs: pcurve },
    )
    .expect("pcurve export");
    let lines = emitter.into_lines();
    let curves = lines
        .iter()
        .filter(|line| line.contains("B_SPLINE_CURVE_WITH_KNOTS"))
        .collect::<Vec<_>>();
    assert_eq!(curves.len(), 2);
    for curve in curves {
        assert!(curve.contains("(6,5,5,6),(-2.,0.,3.,7.)"));
    }
}

#[test]
fn a_join_of_pieces_apart_has_no_record() {
    let knots = [0.0, 0.0, 1.0, 1.0, 2.0, 2.0, 3.0, 3.0];
    let line = |x: [f64; 6]| x.map(|x| (Point3::new(x, 0.0, 0.0), 1.0));
    assert!(curve_joins(&line([1.0, 2.0, 2.0, 3.0, 4.0, 5.0]), &knots, 1).is_none());
    let written = curve_joins(&line([1.0, 2.0, 2.0, 3.0, 3.0, 5.0]), &knots, 1);
    let written = written.expect("both joins meet");
    assert_eq!(written.multiplicities, [2, 1, 1, 2]);
    assert_eq!(written.poles, [(0, 1.0), (1, 1.0), (3, 1.0), (5, 1.0)]);
}

#[test]
fn a_join_of_one_point_with_two_weights_scales_the_second_piece() {
    let poles = [(0.0, 1.0), (1.0, 2.0), (1.0, 4.0), (2.0, 6.0)];
    let poles = poles.map(|(x, weight)| (Point3::new(x, 0.0, 0.0), weight));
    let written = curve_joins(&poles, &[0.0, 0.0, 1.0, 1.0, 2.0, 2.0], 1).expect("one curve");
    assert_eq!(written.poles, [(0, 1.0), (1, 1.0), (3, 0.5)]);
}

#[test]
fn a_join_at_zero_of_either_sign_is_one_pole() {
    let pole = |x: f64| Point3::new(x, 1.0, 0.0);
    let knots = vec![0.0, 0.0, 1.0, 1.0, 2.0, 2.0];
    let poles = vec![Point3::new(3.0, 0.0, 0.0), pole(0.0), pole(-0.0), pole(4.0)];
    let curve = NurbsCurve::from_lanes(1, knots, poles, None, false).expect("source curve");
    let mut emitter = crate::writer::Emitter::new();
    super::super::nurbs_curve(&mut emitter, &curve).expect("written curve");
    let lines = emitter.into_lines().join("\n");
    assert!(lines.contains("(2,1,2),(0.,1.,2.)"), "{lines}");
}

#[test]
fn a_spline_with_a_weight_that_is_not_positive_has_no_record() {
    use cadmpeg_ir::geometry::SolvedCurveGeometry;

    let knots = vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0];
    let flat = [(0.0, 0.0), (1.0, 1.0), (2.0, 0.0)];
    let weights = Some(vec![1.0, -1.0, 1.0]);
    let points = flat.map(|(x, y)| Point3::new(x, y, 0.0)).to_vec();
    let curve = NurbsCurve::from_lanes(2, knots.clone(), points, weights.clone(), false)
        .map(SolvedCurveGeometry::Nurbs)
        .expect("source curve");
    let points = flat.map(|(x, y)| Point2::new(x, y)).to_vec();
    let nurbs = PcurveNurbs::from_lanes(2, knots, points, weights, false).expect("source pcurve");
    let mut emitter = crate::writer::Emitter::new();
    assert!(!super::super::leaf_curve_is_supported(&curve));
    assert!(super::super::curve(&mut emitter, &curve).is_none());
    let pcurve = super::super::PcurveGeometry::Nurbs { nurbs };
    assert!(super::super::pcurve(&mut emitter, &pcurve).is_none());
    assert!(emitter.into_lines().is_empty());
}

fn written_joins(stations: &[(f64, f64)], across: bool) -> Option<String> {
    use cadmpeg_ir::geometry::nurbs::{NurbsSurface, NurbsSurfaceAxis, NurbsSurfaceLanes};

    let joined = NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0, 2.0, 2.0], false);
    let straight = NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false);
    let grid = |value: &dyn Fn(usize, f64) -> f64| -> Vec<Vec<f64>> {
        if across {
            [0.0, 5.0]
                .map(|y| (0..stations.len()).map(|i| value(i, y)).collect())
                .to_vec()
        } else {
            (0..stations.len())
                .map(|i| [0.0, 5.0].map(|y| value(i, y)).to_vec())
                .collect()
        }
    };
    let x = grid(&|i, _| stations[i].0);
    let y = grid(&|_, y| y);
    let points = x
        .iter()
        .zip(&y)
        .map(|(x, y)| {
            x.iter()
                .zip(y)
                .map(|(&x, &y)| Point3::new(x, y, 0.0))
                .collect()
        })
        .collect();
    let weights = stations
        .iter()
        .any(|station| station.1 != 1.0)
        .then(|| grid(&|i, _| stations[i].1));
    let (u, v) = if across {
        (straight, joined)
    } else {
        (joined, straight)
    };
    let surface = NurbsSurface::from_lanes(u, v, NurbsSurfaceLanes::new(points, weights), false)
        .expect("source surface");
    let mut emitter = crate::writer::Emitter::new();
    super::super::nurbs_surface(&mut emitter, &surface)?;
    emitter
        .into_lines()
        .into_iter()
        .find(|line| line.contains("B_SPLINE_SURFACE"))
}

#[test]
fn a_surface_states_an_interior_join_of_equal_poles_at_its_degree() {
    let polynomial = [(0.0, 1.0), (3.0, 1.0), (3.0, 1.0), (4.0, 1.0)];
    let rational = polynomial.map(|(x, _)| (x, 1.0 + x));
    let record = written_joins(&polynomial, false).expect("a record");
    assert!(record.contains("((#1,#2),(#3,#4),(#5,#6))"), "{record}");
    assert!(
        record.contains("(2,1,2),(2,2),(0.,1.,2.),(0.,1.)"),
        "{record}"
    );
    let record = written_joins(&polynomial, true).expect("a record");
    assert!(record.contains("((#1,#2,#3),(#4,#5,#6))"), "{record}");
    assert!(
        record.contains("(2,2),(2,1,2),(0.,1.),(0.,1.,2.)"),
        "{record}"
    );
    let record = written_joins(&rational, false).expect("a record");
    assert!(record.contains("((1.,1.),(4.,4.),(5.,5.))"), "{record}");
    let record = written_joins(&rational, true).expect("a record");
    assert!(record.contains("((1.,4.,5.),(1.,4.,5.))"), "{record}");
}

#[test]
fn a_surface_with_an_interior_join_of_different_poles_has_no_record() {
    let apart = [(0.0, 1.0), (3.0, 1.0), (3.5, 1.0), (4.0, 1.0)];
    assert_eq!(written_joins(&apart, false), None);
    assert_eq!(written_joins(&apart, true), None);
}

#[test]
fn periodic_curve_knots_and_poles_remain_in_their_native_convention() {
    let poles = [1.0, 2.0, 2.0, 3.0].map(|x| (Point3::new(x, 0.0, 0.0), 1.0));
    let knots = [0.0, 0.0, 1.0, 1.0, 2.0, 2.0];
    let written = direction(&poles, &knots, 1, true, 0.0).joined();
    let written = written.expect("a periodic direction");
    assert_eq!(written.multiplicities, [2, 2, 2]);
    assert_eq!(written.poles, [0, 1, 2, 3].map(|pole| (pole, 1.0)));
}

#[test]
fn a_surface_join_whose_weights_agree_to_rounding_is_written() {
    let root = std::f64::consts::FRAC_1_SQRT_2;
    let joined = |share: f64| {
        use cadmpeg_ir::geometry::nurbs::{NurbsSurface, NurbsSurfaceAxis, NurbsSurfaceLanes};

        let u = NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0, 2.0, 2.0], false);
        let v = NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false);
        let points = [0.0, 1.0, 1.0, 2.0]
            .map(|x| vec![Point3::new(x, 0.0, 0.0), Point3::new(x, 1.0, 0.0)])
            .to_vec();
        let weights = [1.0, 1.0, 1.0 + share, 1.0]
            .map(|factor| vec![1.0, root * factor])
            .to_vec();
        let lanes = NurbsSurfaceLanes::new(points, Some(weights));
        let surface = NurbsSurface::from_lanes(u, v, lanes, false).expect("surface");
        super::super::nurbs_surface(&mut crate::writer::Emitter::new(), &surface).is_some()
    };
    for share in [0.0, 1.0e-15, 1.0e-14, 1.0e-12, 1.0e-9] {
        assert!(joined(share), "{share:e}");
    }
    assert!(!joined(0.1));
}

#[test]
fn a_spline_has_a_piece_on_each_side_of_a_gap() {
    let poles = [0.0, 1.0, 1.0, 2.0, 5.0, 6.0].map(|x| (Point3::new(x, 0.0, 0.0), 1.0));
    let knots = [0.0, 0.0, 1.0, 1.0, 2.0, 2.0, 3.0, 3.0];
    let pieces = direction(&poles, &knots, 1, false, 1.0e-3).pieces();
    assert_eq!(pieces, [[0.0, 2.0], [2.0, 3.0]]);
}
