// SPDX-License-Identifier: Apache-2.0
//! The one chain that the curves of a sketch make.

use crate::resolved_features::sweeps::paths;
use crate::sole::sole;
use cadmpeg_ir::design::ops::sketch::{EntityDefinition, Planar, PlanarCurve};
use cadmpeg_ir::scalar::FinitePoint2;

pub(super) fn order(curves: &[&PlanarCurve]) -> Option<(Vec<usize>, bool)> {
    let ends = curves
        .iter()
        .map(|curve| Some(curve.ends()?.map(FinitePoint2::get)))
        .collect::<Vec<_>>();
    let is_line = |curve: usize| matches!(curves[curve], PlanarCurve::Line { .. });
    paths::order(&ends, is_line, |curve| curve)
}

/// The one chain of the curves of a sketch that holds curves and copies of them, which `copied`
/// tells: the chain of the curves or that of the copies, whichever has a free end that
/// `on_section` holds for.
pub(super) fn of_copies(
    curves: &[&PlanarCurve],
    copied: &[bool],
    on_section: impl Fn(FinitePoint2) -> bool,
) -> Option<(Vec<usize>, bool)> {
    let chains = [false, true].into_iter().filter_map(|side| {
        let members = copied.iter().enumerate();
        let members = members.filter(|(_, copied)| **copied == side);
        let members = members.map(|(index, _)| index).collect::<Vec<_>>();
        let chain = members.iter().map(|index| curves[*index]);
        let chain = chain.collect::<Vec<_>>();
        let (order, along) = order(&chain)?;
        let ends = chain.iter().filter_map(|curve| curve.ends()).flatten();
        let ends = ends.collect::<Vec<_>>();
        let met = |end: &FinitePoint2| {
            let near = |other: &&FinitePoint2| {
                let (end, other) = (end.get(), other.get());
                (end.u - other.u).hypot(end.v - other.v) <= paths::PATH_JOIN_TOLERANCE_MM
            };
            ends.iter().filter(near).count() > 1
        };
        let reaches = ends.iter().any(|end| !met(end) && on_section(*end));
        reaches.then(|| (order.into_iter().map(|at| members[at]).collect(), along))
    });
    sole(chains)
}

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
    use cadmpeg_ir::scalar::{FinitePoint2, UnitVector2};

    use super::{of_copies, order};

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
    fn the_path_is_the_chain_of_copies_or_of_their_sources_that_ends_on_the_section() {
        let curves = [
            line([0.0, 0.0], [5.0, 0.0]),
            line([0.0, 0.0], [3.0, 0.0]),
            line([0.0, 0.0], [0.0, 5.0]),
            line([0.0, 0.0], [0.0, 6.0]),
        ];
        let curves = curves.iter().collect::<Vec<_>>();
        let copied = [false, true, false, true];
        let ending = |at: [f64; 2]| {
            let on_section = |end: FinitePoint2| end == point(at[0], at[1]);
            let read = of_copies(&curves, &copied, on_section);
            read.map(|(mut order, _)| {
                order.sort_unstable();
                order
            })
        };
        assert_eq!(order(&curves), None);
        assert_eq!(ending([3.0, 0.0]), Some(vec![1, 3]));
        assert_eq!(ending([5.0, 0.0]), Some(vec![0, 2]));
        // The point that both chains pass, and no end.
        assert_eq!(ending([0.0, 0.0]), None);
        assert_eq!(ending([9.0, 9.0]), None);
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
        assert_eq!(order(&[&late, &early]), Some((vec![1, 0], true)));
        let against = line([30.0, 0.0], [20.0, 0.0]);
        let mixed = order(&[&late, &against, &early]);
        assert_eq!(mixed, Some((vec![2, 0, 1], false)));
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
