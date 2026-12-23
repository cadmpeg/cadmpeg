// SPDX-License-Identifier: Apache-2.0
use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::names::CodecName;
use cadmpeg_ir::design::options::NativeOption;
use cadmpeg_ir::document::CadIr;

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
        PlanarCurve::Point(_) | PlanarCurve::Circle { .. } => Ok(None),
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
    /// Whether the side is stated against the first sketch curve of a chain.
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

/// The side of the open chains of `curves`, which are in member-list order.
/// `written` holds the curves of the sketch in the order that the document
/// states them.
fn chain_side(
    curves: &[(u32, PlanarCurve)],
    unread: bool,
    clockwise: &BTreeSet<u32>,
    written: &[u32],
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
        let anchor = *component.iter().min().ok_or("empty chain")?;
        let first = written
            .iter()
            .find_map(|key| component.iter().copied().find(|i| edges[*i].0 == *key))
            .ok_or("the sketch states no curve of an open chain")?;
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
    ir: &CadIr,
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
                matches!(curve, PlanarCurve::Arc { .. })
                    && crate::sketches::clockwise_member(cluster, *key)
            })
            .map(|(key, _)| *key)
            .collect();
        let keys = curves.iter().map(|(key, _)| *key);
        let written = crate::sketches::written_members(ir, *profile, keys);
        if let Some(side) = chain_side(&curves, unread, &clockwise, &written)? {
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
    ir: &CadIr,
    cluster: &Cluster<'_>,
    types: &TypeTable,
    object: &Object<'_>,
    end: usize,
    profiles: &[u32],
    run: &ProfileRun<'_>,
) -> Result<(BTreeMap<CodecName, NativeOption>, bool), String> {
    let mut options = BTreeMap::new();
    let Some(open) = open_chain(ir, cluster, types, profiles)? else {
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

    /// The side of `curves` in a sketch that states them in key order.
    fn side_of(
        curves: &[(u32, PlanarCurve)],
        unread: bool,
        clockwise: &[u32],
    ) -> Result<Option<OpenSide>, String> {
        let mut written = curves.iter().map(|(key, _)| *key).collect::<Vec<_>>();
        written.sort_unstable();
        let clockwise = clockwise.iter().copied().collect();
        chain_side(curves, unread, &clockwise, &written)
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
    fn the_first_listed_member_sets_the_walk() {
        let a = [0., 0.];
        let b = [1., 0.];
        let c = [2., 1.];
        let d = [3., 1.];
        // Each side is relative to the line with key 1, which the sketch
        // states first.
        for (curves, expected) in [
            (vec![line(1, a, b), line(2, c, b)], false),
            (vec![line(1, b, a), line(2, b, c)], true),
            (vec![line(2, b, c), line(1, a, b)], true),
            (vec![line(2, c, b), line(1, b, a)], false),
            (vec![line(2, c, b), line(1, a, b)], true),
            (vec![line(3, c, d), line(2, b, c), line(1, a, b)], true),
            (vec![line(2, b, c), line(3, c, d), line(1, a, b)], true),
            (vec![line(1, b, c), line(2, a, b), line(3, c, d)], true),
            (vec![line(3, a, b), line(1, b, c), line(2, c, d)], false),
        ] {
            assert_eq!(side_of(&curves, false, &[]), Ok(Some(one(expected))));
        }
    }

    #[test]
    fn the_side_is_relative_to_the_curve_that_the_sketch_states_first() {
        let curves = [line(1, [0., 0.], [1., 0.]), line(2, [2., 0.], [1., 0.])];
        let side = |written: &[u32]| chain_side(&curves, false, &BTreeSet::new(), written);
        assert_eq!(side(&[1, 2]), Ok(Some(one(false))));
        assert_eq!(side(&[2, 1]), Ok(Some(one(true))));
        assert!(side(&[]).is_err());
    }

    #[test]
    fn a_line_listed_before_a_curve_sets_the_walk() {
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
            assert_eq!(side_of(&curves, false, &[]), Ok(Some(one(true))));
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
        assert_eq!(side_of(&curves, false, &[1]), Ok(Some(one(true))));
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
        assert!(side_of(&curves, false, &[]).is_err());
        let curves = vec![
            line(1, [1., 0.], [0., 0.]),
            line(2, [1., 0.], [2., 0.]),
            line(3, [0., 2.], [1., 2.]),
        ];
        assert!(side_of(&curves, false, &[]).is_err());
        assert!(side_of(&curves[..2], true, &[]).is_err());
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
        assert_eq!(side_of(&curves, false, &[]), Ok(None));
        assert_eq!(side_of(&curves, true, &[]), Ok(None));
        curves.push(line(7, [0., 5.], [1., 5.]));
        assert_eq!(side_of(&curves, false, &[]), Ok(Some(one(false))));
    }
}
