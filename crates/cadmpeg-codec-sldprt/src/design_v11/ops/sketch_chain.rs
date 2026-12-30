// SPDX-License-Identifier: Apache-2.0
//! The one chain that the curves of a sketch make.

use crate::resolved_features::sweeps::paths;
use cadmpeg_ir::design::ops::sketch::PlanarCurve;
use cadmpeg_ir::scalar::FinitePoint2;

/// The order of the chain of `curves`, each with its evaluated ends where it
/// states none, as a spline without end knots.
pub(super) fn order(
    curves: &[(&PlanarCurve, Option<[FinitePoint2; 2]>)],
) -> Option<(Vec<usize>, bool)> {
    let ends = curves
        .iter()
        .map(|(curve, evaluated)| Some(curve.ends().or(*evaluated)?.map(FinitePoint2::get)))
        .collect::<Vec<_>>();
    let is_line = |curve: usize| matches!(curves[curve].0, PlanarCurve::Line { .. });
    paths::order(&ends, is_line, |curve| curve)
}

#[cfg(test)]
mod tests {
    use cadmpeg_ir::design::ops::sketch::PlanarCurve;
    use cadmpeg_ir::math::Point2;
    use cadmpeg_ir::scalar::{Angle, PositiveLength};
    use cadmpeg_ir::scalar::{FinitePoint2, UnitVector2};

    use super::order;

    fn point(u: f64, v: f64) -> FinitePoint2 {
        FinitePoint2::new(Point2::new(u, v)).expect("a finite point")
    }

    fn line(start: [f64; 2], end: [f64; 2]) -> PlanarCurve {
        PlanarCurve::Line {
            start: point(start[0], start[1]),
            end: point(end[0], end[1]),
        }
    }

    fn ordered(curves: &[&PlanarCurve]) -> Option<(Vec<usize>, bool)> {
        let ctx = cadmpeg_core::decode::test_support::service_decode_context();
        let ends = |curve: &&PlanarCurve| curve.evaluated_ends(&ctx).unwrap();
        order(
            &curves
                .iter()
                .map(|curve| (*curve, ends(curve)))
                .collect::<Vec<_>>(),
        )
    }

    fn chain(curves: &[PlanarCurve]) -> Option<Vec<usize>> {
        ordered(&curves.iter().collect::<Vec<_>>()).map(|(order, _)| order)
    }

    #[test]
    fn the_curves_of_a_chain_stand_in_its_order() {
        let first = line([0.0, 0.0], [0.0, -5.0]);
        let last = line([3.0, 0.0], [2.0, 0.0]);
        let arc = PlanarCurve::Arc {
            center: point(1.0, 0.0),
            radius: PositiveLength::new(1.0).unwrap(),
            start: Angle::new(0.0).unwrap(),
            end: Angle::new(std::f64::consts::FRAC_PI_2).unwrap(),
        };
        let bridge = line([1.0, 1.0], [0.0, 0.0]);
        let oval = PlanarCurve::Ellipse {
            center: point(0.0, 0.0),
            major: UnitVector2::new([1.0, 0.0]).unwrap(),
            radii: [2.0, 1.0].map(|radius| PositiveLength::new(radius).unwrap()),
            range: Some([0.0, std::f64::consts::FRAC_PI_2].map(|at| Angle::new(at).unwrap())),
        };
        let down = line([0.0, 1.0], [0.0, 0.0]);
        assert_eq!(chain(&[down, oval, last.clone()]), Some(vec![2, 1, 0]));
        let curves = [bridge, first, arc, last];
        assert_eq!(chain(&curves), Some(vec![3, 2, 0, 1]));
        assert_eq!(chain(&curves[..2]), Some(vec![0, 1]));
    }

    #[test]
    fn an_open_chain_runs_the_way_of_its_curves() {
        let late = line([10.0, 0.0], [20.0, 0.0]);
        let early = line([0.0, 0.0], [10.0, 0.0]);
        assert_eq!(chain(&[late.clone(), early.clone()]), Some(vec![1, 0]));
        assert_eq!(ordered(&[&late, &early]), Some((vec![1, 0], true)));
        let against = line([30.0, 0.0], [20.0, 0.0]);
        let mixed = ordered(&[&late, &against, &early]);
        assert_eq!(mixed, Some((vec![2, 0, 1], false)));
    }

    #[test]
    fn a_spline_without_end_knots_joins_the_chain() {
        let spline = cadmpeg_ir::geometry::pcurve::PcurveNurbs::from_lanes(
            1,
            vec![0.0, 1.0, 2.0, 3.0],
            vec![Point2::new(10.0, 0.0), Point2::new(20.0, 0.0)],
            None,
            false,
        )
        .unwrap();
        let first = line([0.0, 0.0], [10.0, 0.0]);
        let curves = [first, PlanarCurve::Nurbs(spline)];
        assert_eq!(chain(&curves), Some(vec![0, 1]));
    }

    #[test]
    fn curves_that_part_or_branch_make_no_chain() {
        let one = line([0.0, 0.0], [1.0, 0.0]);
        let apart = line([2.0, 0.0], [3.0, 0.0]);
        assert_eq!(chain(&[one.clone(), apart]), None);
        let branch = [[1.0, 1.0], [2.0, 0.0]].map(|end| line([1.0, 0.0], end));
        let [left, right] = branch;
        assert_eq!(chain(&[one.clone(), left, right]), None);
        let circle = PlanarCurve::Circle {
            center: point(0.0, 0.0),
            radius: PositiveLength::new(1.0).unwrap(),
        };
        assert_eq!(ordered(&[&circle]), Some((vec![0], false)));
        assert_eq!(chain(&[one, circle]), None);
        assert_eq!(chain(&[]), None);
    }
}
