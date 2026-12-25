// SPDX-License-Identifier: Apache-2.0
//! The one chain that the curves of a sketch make.

use cadmpeg_ir::design::ops::sketch::{EntityDefinition, Planar, PlanarCurve};
use cadmpeg_ir::design::regions::chains::path;
use cadmpeg_ir::math::point_grid::PointGrid;
use cadmpeg_ir::math::Point2;

/// How far the ends of two curves of a chain can lie apart, in millimetres.
const EPS_CHAIN_END_MM: f64 = 1.0e-6;

/// The order in which `curves` make one chain, open or closed, by their
/// indices. The chain runs the way in which more of its curves run from their
/// own start to their own end; the flag is whether the stored curves state that
/// way and its start: all of them run it, and an end is free. A closed chain
/// has no free end, so its start is the first curve. `None` where they make
/// none, or where a curve has no known ends and is not alone.
pub(super) fn order(curves: &[&PlanarCurve]) -> Option<(Vec<usize>, bool)> {
    if let [curve] = curves {
        if curve.ends().is_none() {
            return Some((vec![0], false));
        }
    }
    let mut joints = PointGrid::<Point2, 2>::new(EPS_CHAIN_END_MM);
    let ends = curves
        .iter()
        .map(|curve| Some(curve.ends()?.map(|end| joints.weld(end.get()))))
        .collect::<Option<Vec<_>>>()?;
    let path = path(&ends, |index| index)?;
    let stated = path.stated();
    let order = path.links.into_iter().map(|link| link.curve).collect();
    Some((order, stated))
}

/// The curve of a sketch entity.
pub(super) fn curve(definition: &EntityDefinition<Planar>) -> Option<&PlanarCurve> {
    match definition {
        EntityDefinition::Free(curve) => Some(curve),
        EntityDefinition::Defined { solved, .. } => solved.as_ref(),
    }
}

#[cfg(test)]
mod tests {
    use cadmpeg_ir::design::ops::sketch::PlanarCurve;
    use cadmpeg_ir::math::Point2;
    use cadmpeg_ir::scalar::{Angle, PositiveLength};
    use cadmpeg_ir::units::{FinitePoint2, UnitVector2};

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

    fn chain(curves: &[PlanarCurve]) -> Option<Vec<usize>> {
        order(&curves.iter().collect::<Vec<_>>()).map(|(order, _)| order)
    }

    #[test]
    fn the_curves_of_a_chain_stand_in_its_order() {
        let first = line([0.0, 0.0], [0.0, -5.0]);
        let last = line([3.0, 0.0], [2.0, 0.0]);
        // A quarter turn about (1, 0) from (2, 0) to (1, 1), and a line to the origin.
        let arc = PlanarCurve::Arc {
            center: point(1.0, 0.0),
            radius: PositiveLength::new(1.0).unwrap(),
            start: Angle::new(0.0).unwrap(),
            end: Angle::new(std::f64::consts::FRAC_PI_2).unwrap(),
        };
        let bridge = line([1.0, 1.0], [0.0, 0.0]);
        // A quarter of the ellipse of radii 2 and 1 from (2, 0) to (0, 1).
        let oval = PlanarCurve::Ellipse {
            center: point(0.0, 0.0),
            major: UnitVector2::new([1.0, 0.0]).unwrap(),
            radii: [2.0, 1.0].map(|radius| PositiveLength::new(radius).unwrap()),
            range: Some([0.0, std::f64::consts::FRAC_PI_2].map(|at| Angle::new(at).unwrap())),
        };
        let down = line([0.0, 1.0], [0.0, 0.0]);
        assert_eq!(chain(&[down, oval, last.clone()]), Some(vec![2, 1, 0]));
        let curves = [bridge, first, arc, last];
        // The last line, the arc and the bridge run towards the first line.
        assert_eq!(chain(&curves), Some(vec![3, 2, 0, 1]));
        assert_eq!(chain(&curves[..2]), Some(vec![0, 1]));
    }

    #[test]
    fn an_open_chain_runs_the_way_of_its_curves() {
        let late = line([10.0, 0.0], [20.0, 0.0]);
        let early = line([0.0, 0.0], [10.0, 0.0]);
        assert_eq!(chain(&[late.clone(), early.clone()]), Some(vec![1, 0]));
        assert_eq!(order(&[&late, &early]), Some((vec![1, 0], true)));
        let against = line([30.0, 0.0], [20.0, 0.0]);
        let mixed = order(&[&late, &against, &early]);
        assert_eq!(mixed, Some((vec![2, 0, 1], false)));
    }

    #[test]
    fn a_closed_chain_starts_at_its_first_curve() {
        let corners = [[0.0, 0.0], [2.0, 0.0], [2.0, 1.0]];
        let sides = [0, 1, 2].map(|at| line(corners[at], corners[(at + 1) % 3]));
        assert_eq!(chain(&sides), Some(vec![0, 1, 2]));
        // No end is free, so the curves do not state the start.
        let sides = sides.iter().collect::<Vec<_>>();
        assert_eq!(order(&sides), Some((vec![0, 1, 2], false)));
        assert_eq!(order(&sides[..1]), Some((vec![0], true)));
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
        assert_eq!(order(&[&circle]), Some((vec![0], false)));
        assert_eq!(chain(&[one, circle]), None);
        assert_eq!(chain(&[]), None);
    }
}
