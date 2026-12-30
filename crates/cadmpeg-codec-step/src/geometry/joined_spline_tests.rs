// SPDX-License-Identifier: Apache-2.0
//! The records of splines whose pieces meet.

use cadmpeg_ir::geometry::nurbs::NurbsCurve;
use cadmpeg_ir::geometry::pcurve::PcurveNurbs;
use cadmpeg_ir::math::{Point2, Point3};
use cadmpeg_test_support::splines::joined_quintics;

#[test]
fn three_dimensional_curves_and_pcurves_emit_shared_join_poles() {
    let (points, references, knots) = joined_quintics();
    let points: Vec<_> = references.iter().map(|&at| points[at]).collect();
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
    super::nurbs_curve(&mut emitter, &curve).expect("curve export");
    super::pcurve(
        &mut emitter,
        &super::PcurveGeometry::Nurbs { nurbs: pcurve },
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
fn a_join_at_zero_of_either_sign_is_one_pole() {
    let pole = |x: f64| Point3::new(x, 1.0, 0.0);
    let knots = vec![0.0, 0.0, 1.0, 1.0, 2.0, 2.0];
    let poles = vec![Point3::new(3.0, 0.0, 0.0), pole(0.0), pole(-0.0), pole(4.0)];
    let curve = NurbsCurve::from_lanes(1, knots, poles, None, false).expect("source curve");
    let mut emitter = crate::writer::Emitter::new();
    super::nurbs_curve(&mut emitter, &curve).expect("written curve");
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
    assert!(!super::leaf_curve_is_supported(&curve, true));
    assert!(super::curve(&mut emitter, &curve).is_none());
    let pcurve = super::PcurveGeometry::Nurbs { nurbs };
    assert!(super::pcurve(&mut emitter, &pcurve).is_none());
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
    super::nurbs_surface(&mut emitter, &surface)?;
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
        super::nurbs_surface(&mut crate::writer::Emitter::new(), &surface).is_some()
    };
    for share in [0.0, 1.0e-15, 1.0e-14, 1.0e-12, 1.0e-9] {
        assert!(joined(share), "{share:e}");
    }
    assert!(!joined(0.1));
}
