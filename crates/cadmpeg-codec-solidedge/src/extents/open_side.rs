// SPDX-License-Identifier: Apache-2.0
use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::names::CodecName;
use cadmpeg_ir::design::options::NativeOption;

use super::{
    double_slot, is, multi_profile_slots, Cluster, Dimension, Object, PlanarCurve, ProfileRun,
    TypeTable,
};

const KEY: &str = "open-profile-side";
const LEFT: &str = "left";
const RIGHT: &str = "right";
const EPS_ENDPOINT: f64 = 1e-6;

/// The stored start and end of a curve that has them. `Ok(None)` is a curve
/// with no end, and an error a curve whose ends are not known.
fn ends(curve: &PlanarCurve) -> Result<Option<[(f64, f64); 2]>, ()> {
    match curve {
        PlanarCurve::Point(_)
        | PlanarCurve::Circle { .. }
        | PlanarCurve::Ellipse { range: None, .. } => Ok(None),
        PlanarCurve::Line { start, end } => {
            let (a, b) = (start.get(), end.get());
            Ok(Some([(a.u, a.v), (b.u, b.v)]))
        }
        PlanarCurve::Arc {
            center,
            radius,
            start,
            end,
        } => {
            let (c, r) = (center.get(), radius.get());
            let at = |angle: f64| (c.u + r * angle.cos(), c.v + r * angle.sin());
            Ok(Some([at(start.get()), at(end.get())]))
        }
        PlanarCurve::Ellipse {
            center,
            major,
            radii: [first, second],
            range: Some(range),
        } => {
            let (c, [x, y]) = (center.get(), major.get());
            Ok(Some(range.map(|angle| {
                let along = first.get() * angle.get().cos();
                let across = second.get() * angle.get().sin();
                (c.u + along * x - across * y, c.v + along * y + across * x)
            })))
        }
        PlanarCurve::Nurbs(spline) => {
            // The reader takes the order from the first knot, so the start is
            // clamped. The end pole is the curve end only for a clamped end.
            let knots = spline.knots();
            let poles = spline.pole_rows().raw_points();
            let (Some(first), Some(last)) = (poles.first(), poles.last()) else {
                return Err(());
            };
            if knots.get(poles.len()) != knots.last() {
                return Err(());
            }
            Ok(Some([(first.u, first.v), (last.u, last.v)]))
        }
        _ => Err(()),
    }
}

/// The side of the open chains of a feature.
#[derive(Debug, Clone, Copy, PartialEq)]
struct OpenSide {
    /// Whether the side is stated against the first written member.
    reverse: bool,
    /// The number of open chains.
    chains: usize,
}

impl OpenSide {
    /// Both parts together, or `None` when they state different sides.
    fn join(self, other: Option<Self>) -> Option<Self> {
        let Some(other) = other else {
            return Some(self);
        };
        (other.reverse == self.reverse).then_some(Self {
            reverse: self.reverse,
            chains: self.chains + other.chains,
        })
    }
}

fn chain_side(
    curves: &[(u32, PlanarCurve)],
    unread: bool,
    clockwise: &BTreeSet<u32>,
) -> Result<Option<OpenSide>, String> {
    let mut unread = unread;
    let mut nodes: Vec<(f64, f64)> = Vec::new();
    let mut edges = Vec::new();
    for (key, curve) in curves {
        let ends = match ends(curve) {
            Ok(Some(ends)) => ends,
            Ok(None) => continue,
            Err(()) => {
                unread = true;
                continue;
            }
        };
        let mut edge = [0; 2];
        for (slot, point) in edge.iter_mut().zip(ends) {
            *slot = nodes
                .iter()
                .position(|n| (n.0 - point.0).hypot(n.1 - point.1) <= EPS_ENDPOINT)
                .unwrap_or_else(|| {
                    nodes.push(point);
                    nodes.len() - 1
                });
        }
        edges.push((*key, edge));
    }
    let mut degree = vec![0; nodes.len()];
    for (_, edge) in &edges {
        degree[edge[0]] += 1;
        degree[edge[1]] += 1;
    }
    // Closed loops, touching ones too, meet every point an even number of
    // times.
    if degree.iter().all(|d| d % 2 == 0) {
        return Ok(None);
    }
    if unread {
        return Err("a profile member does not read, so the profile can be open".into());
    }
    let mut visited = vec![false; edges.len()];
    let mut result = None;
    for seed in 0..edges.len() {
        if visited[seed] {
            continue;
        }
        let mut component = vec![seed];
        visited[seed] = true;
        let mut cursor = 0;
        while cursor < component.len() {
            let edge = edges[component[cursor]].1;
            for (i, (_, other)) in edges.iter().enumerate() {
                if !visited[i] && other.iter().any(|n| edge.contains(n)) {
                    visited[i] = true;
                    component.push(i);
                }
            }
            cursor += 1;
        }
        let meets = |test: fn(usize) -> bool| {
            component
                .iter()
                .any(|i| edges[*i].1.iter().any(|n| test(degree[*n])))
        };
        if !meets(|d| d % 2 == 1) {
            continue;
        }
        if meets(|d| d > 2) {
            return Err("profile members branch at an endpoint".into());
        }
        let anchor = *component
            .iter()
            .min_by_key(|i| edges[**i].0)
            .ok_or("empty chain")?;
        let first = *component.iter().min().ok_or("empty chain")?;
        let mut reversed = vec![None; edges.len()];
        reversed[anchor] = Some(degree[edges[anchor].1[0]] == 2);
        let mut pending = vec![anchor];
        while let Some(i) = pending.pop() {
            let edge = edges[i].1;
            let flip = reversed[i].ok_or("missing chain direction")?;
            for j in &component {
                if reversed[*j].is_some() {
                    continue;
                }
                for (a, node) in edge.iter().enumerate() {
                    if let Some(b) = edges[*j].1.iter().position(|n| n == node) {
                        reversed[*j] = Some(flip ^ (a == b));
                        pending.push(*j);
                    }
                }
            }
        }
        let side = reversed[first].ok_or("chain direction does not read")?
            ^ clockwise.contains(&edges[first].0);
        let side = OpenSide {
            reverse: side,
            chains: 1,
        };
        result = Some(
            side.join(result)
                .ok_or("separate open chains select different sides")?,
        );
    }
    Ok(result)
}

fn open_chain(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    profiles: &[u32],
) -> Result<Option<OpenSide>, String> {
    let mut result = None;
    for profile in profiles {
        let Ok((curves, unread)) = crate::sketches::profile_side_curves(cluster, types, *profile)
        else {
            continue;
        };
        let clockwise = curves
            .iter()
            .filter(|(key, curve)| {
                matches!(curve, PlanarCurve::Arc { .. } | PlanarCurve::Ellipse { .. })
                    && crate::sketches::clockwise_member(cluster, types, *key)
            })
            .map(|(key, _)| *key)
            .collect();
        if let Some(side) = chain_side(&curves, unread, &clockwise)? {
            result = Some(
                side.join(result)
                    .ok_or("open profiles select different sides")?,
            );
        }
    }
    Ok(result)
}

/// The side of an open profile, and whether several open chains share it.
pub(super) fn read(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    object: &Object<'_>,
    end: usize,
    profiles: &[u32],
    run: &ProfileRun<'_>,
) -> Result<(BTreeMap<CodecName, NativeOption>, bool), String> {
    let mut options = BTreeMap::new();
    let Some(open) = open_chain(cluster, types, profiles)? else {
        return Ok((options, false));
    };
    if run.stored != run.sketches.len() {
        return Err("not every profile reads".into());
    }
    let shift = run
        .stored
        .checked_sub(1)
        .and_then(|n| n.checked_mul(crate::sketches::LOFT_SECTION_STRIDE))
        .and_then(|n| end.checked_add(n))
        .ok_or("profile-side offset overflows")?;
    let value = double_slot(
        cluster,
        types,
        object,
        shift,
        multi_profile_slots::PROFILE_SIDE,
        "open-profile side",
    )?;
    let side = if is(value, 1.0) {
        LEFT
    } else if is(value, 2.0) {
        RIGHT
    } else {
        return Err("the open-profile side value is not 1 or 2".into());
    };
    let side = if open.reverse {
        if side == LEFT {
            RIGHT
        } else {
            LEFT
        }
    } else {
        side
    };
    let key = CodecName::new(&cadmpeg_ir::codec_id!("solidedge"), KEY)
        .ok_or("invalid open-profile side key")?;
    let text = NonBlankString::new(side.to_owned()).ok_or("empty open-profile side token")?;
    options.insert(key, NativeOption::Text(Dimension::Literal(text)));
    Ok((options, open.chains > 1))
}

#[cfg(test)]
mod tests {
    use super::*;
    use cadmpeg_ir::math::Point2;
    use cadmpeg_ir::units::FinitePoint2;

    fn one(reverse: bool) -> OpenSide {
        OpenSide { reverse, chains: 1 }
    }

    fn line(key: u32, a: [f64; 2], b: [f64; 2]) -> (u32, PlanarCurve) {
        let point = |p: [f64; 2]| FinitePoint2::new(Point2 { u: p[0], v: p[1] }).unwrap();
        (
            key,
            PlanarCurve::Line {
                start: point(a),
                end: point(b),
            },
        )
    }

    #[test]
    fn reversed_and_unordered_members_follow_the_lowest_key() {
        let a = [0., 0.];
        let b = [1., 0.];
        let c = [2., 1.];
        let d = [3., 1.];
        for (curves, expected) in [
            (vec![line(1, a, b), line(2, c, b)], false),
            (vec![line(1, b, a), line(2, b, c)], true),
            (vec![line(2, b, c), line(1, a, b)], false),
            (vec![line(1, b, c), line(2, a, b), line(3, c, d)], true),
            (vec![line(1, c, b), line(2, a, b), line(3, c, d)], true),
        ] {
            assert_eq!(
                chain_side(&curves, false, &BTreeSet::new()),
                Ok(Some(one(expected)))
            );
        }
    }

    #[test]
    fn curves_created_first_can_be_written_after_a_line() {
        use cadmpeg_ir::geometry::pcurve::PcurveNurbs;
        use cadmpeg_ir::scalar::{Angle, PositiveLength};
        let point = |u, v| FinitePoint2::new(Point2 { u, v }).unwrap();
        let arc = PlanarCurve::Arc {
            center: point(0., 0.),
            radius: PositiveLength::new(1.).unwrap(),
            start: Angle::new(0.).unwrap(),
            end: Angle::new(std::f64::consts::FRAC_PI_2).unwrap(),
        };
        let spline = PlanarCurve::Nurbs(
            PcurveNurbs::from_lanes(
                1,
                vec![0., 0., 1., 1.],
                vec![point(1., 0.), point(0., 1.)],
                None,
                false,
            )
            .unwrap(),
        );
        for curve in [arc, spline] {
            let curves = vec![line(2, [0., 1.], [-1., 1.]), (1, curve)];
            assert_eq!(
                chain_side(&curves, false, &BTreeSet::new()),
                Ok(Some(one(false)))
            );
        }
    }

    #[test]
    fn clockwise_arc_ends_follow_stored_travel() {
        use cadmpeg_ir::scalar::{Angle, PositiveLength};
        let point = |u, v| FinitePoint2::new(Point2 { u, v }).unwrap();
        let arc = PlanarCurve::Arc {
            center: point(0., 0.),
            radius: PositiveLength::new(1.).unwrap(),
            start: Angle::new(std::f64::consts::FRAC_PI_2).unwrap(),
            end: Angle::new(0.).unwrap(),
        };
        let curves = vec![(1, arc), line(2, [1., 0.], [2., 0.])];
        assert_eq!(
            chain_side(&curves, false, &BTreeSet::from([1])),
            Ok(Some(one(true)))
        );
    }

    #[test]
    fn unclamped_spline_end_is_refused() {
        use cadmpeg_ir::geometry::pcurve::PcurveNurbs;
        let point = |u, v| FinitePoint2::new(Point2 { u, v }).unwrap();
        let spline = PlanarCurve::Nurbs(
            PcurveNurbs::from_lanes(
                2,
                vec![0., 0., 0., 1., 1., 2., 2.],
                vec![point(0., 0.), point(1., 1.), point(2., 1.), point(3., 0.)],
                None,
                false,
            )
            .unwrap(),
        );
        assert!(ends(&spline).is_err());
    }

    #[test]
    fn conflicting_chains_and_branching_are_refused() {
        let curves = vec![
            line(1, [0., 0.], [1., 0.]),
            line(2, [1., 0.], [2., 0.]),
            line(3, [1., 0.], [1., 1.]),
        ];
        assert!(chain_side(&curves, false, &BTreeSet::new()).is_err());
        let curves = vec![
            line(1, [1., 0.], [0., 0.]),
            line(2, [1., 0.], [2., 0.]),
            line(3, [0., 2.], [1., 2.]),
        ];
        assert!(chain_side(&curves, false, &BTreeSet::new()).is_err());
        assert!(chain_side(&curves[..2], true, &BTreeSet::new()).is_err());
    }

    #[test]
    fn touching_closed_loops_do_not_branch_an_open_chain() {
        let triangle = |key: u32, s: f64| {
            [
                line(key, [0., 0.], [s, 0.]),
                line(key + 1, [s, 0.], [s, s]),
                line(key + 2, [s, s], [0., 0.]),
            ]
        };
        let mut curves = Vec::from(triangle(1, 1.));
        curves.extend(triangle(4, -1.));
        assert_eq!(chain_side(&curves, false, &BTreeSet::new()), Ok(None));
        assert_eq!(chain_side(&curves, true, &BTreeSet::new()), Ok(None));
        curves.push(line(7, [0., 5.], [1., 5.]));
        assert_eq!(
            chain_side(&curves, false, &BTreeSet::new()),
            Ok(Some(one(false)))
        );
    }
}
