// SPDX-License-Identifier: Apache-2.0
use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::names::CodecName;
use cadmpeg_ir::design::options::{NativeOption, NativeOptions};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::report::loss::LossNote;

use super::{
    double_slot, is, multi_profile_slots, Cluster, Dimension, Object, PlanarCurve, ProfileRun,
    TypeTable,
};
use crate::loss::SolidEdgeLossCode;
use crate::sketches::current_members::{curve_ends, EPS_ENDPOINT};

const KEY: &str = "open-profile-side";
const LEFT: &str = "left";
const RIGHT: &str = "right";

/// The side of the open chains of a feature.
#[derive(Debug, Clone, Copy, PartialEq)]
struct OpenSide {
    /// Whether the side is stated against the first sketch curve of a chain.
    reverse: bool,
    assumed: Assumed,
}

/// The parts of an open-profile side that the document does not settle.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(super) struct Assumed {
    /// The walk of a chain.
    pub(super) walk: bool,
    /// The material that several chains of one profile select together.
    pub(super) shared: bool,
    /// The material that the chains of several profiles select together.
    pub(super) separate: bool,
}

impl OpenSide {
    /// Both parts together, or `None` when they state different sides.
    fn join(self, other: Option<Self>) -> Option<Self> {
        let Some(other) = other else {
            return Some(self);
        };
        (other.reverse == self.reverse).then_some(Self {
            reverse: self.reverse,
            assumed: Assumed {
                walk: self.assumed.walk || other.assumed.walk,
                shared: self.assumed.shared || other.assumed.shared,
                separate: self.assumed.separate || other.assumed.separate,
            },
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
        let ends = match curve_ends(curve) {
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
        let settled = component.iter().all(|i| {
            curves.iter().any(|(key, curve)| {
                *key == edges[*i].0
                    && matches!(
                        curve,
                        PlanarCurve::Line { .. } | PlanarCurve::Arc { .. } | PlanarCurve::Nurbs(_)
                    )
            })
        });
        let free_end = edges[anchor].1.iter().any(|n| degree[*n] == 1);
        let side = OpenSide {
            reverse: side,
            assumed: Assumed {
                walk: !settled || !free_end,
                shared: result.is_some(),
                separate: false,
            },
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
    let mut order = Vec::new();
    let mut grouped = BTreeMap::<cadmpeg_ir::design::ids::SketchId, Vec<u32>>::new();
    let mut ungrouped = Vec::new();
    for &profile in profiles {
        if let Some(sketch) = crate::sketches::sketch_of_profile(ir, profile) {
            let entry = grouped.entry(sketch.id.clone()).or_insert_with(|| {
                order.push(sketch.id.clone());
                Vec::new()
            });
            if !entry.contains(&profile) {
                entry.push(profile);
            }
        } else {
            ungrouped.push(profile);
        }
    }
    let mut result = None;
    for sketch in order {
        let mut curves = Vec::new();
        let mut seen = BTreeSet::new();
        let mut unread = false;
        let mut clockwise = BTreeSet::new();
        let mut pairs = Vec::new();
        for profile in &grouped[&sketch] {
            let Ok((profile_curves, profile_unread)) =
                crate::sketches::profile_side_curves(cluster, types, *profile)
            else {
                continue;
            };
            unread |= profile_unread;
            for (key, curve) in profile_curves {
                if !seen.insert(key) {
                    continue;
                }
                if matches!(curve, PlanarCurve::Arc { .. } | PlanarCurve::Ellipse { .. })
                    && crate::sketches::clockwise_member(cluster, types, key)
                {
                    clockwise.insert(key);
                }
                pairs.push((*profile, key));
                curves.push((key, curve));
            }
        }
        let written = crate::sketches::written_in_sketch(ir, &sketch, &pairs);
        if let Some(mut side) = chain_side(&curves, unread, &clockwise, &written)? {
            side.assumed.separate = result.is_some();
            result = Some(
                side.join(result)
                    .ok_or("open profiles select different sides")?,
            );
        }
    }
    for profile in ungrouped {
        let Ok((curves, unread)) = crate::sketches::profile_side_curves(cluster, types, profile)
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
        let keys = curves.iter().map(|(key, _)| *key);
        let written = crate::sketches::written_members(ir, profile, keys);
        if let Some(mut side) = chain_side(&curves, unread, &clockwise, &written)? {
            side.assumed.separate = result.is_some();
            result = Some(
                side.join(result)
                    .ok_or("open profiles select different sides")?,
            );
        }
    }
    Ok(result)
}

/// State the side that [`read`] gives on the native options `target` of a
/// feature, and charge its assumptions or its absence (§6.2). `charge_chains`
/// says that the material of several chains is an assumption for the feature.
pub(super) fn state(
    side: Result<(BTreeMap<CodecName, NativeOption>, Assumed), String>,
    object: u32,
    charge_chains: bool,
    target: &mut NativeOptions,
    losses: &mut Vec<LossNote>,
) {
    let (options, assumed) = match side {
        Ok(read) => read,
        Err(reason) => {
            losses.push(
                SolidEdgeLossCode::FeatureOpenProfileSideUnread
                    .note(format!("feature object {object:#x}: {reason}")),
            );
            return;
        }
    };
    if assumed.walk && !options.is_empty() {
        losses.push(SolidEdgeLossCode::FeatureOpenProfileSideAssumed.note(format!(
            "feature object {object:#x}: other members join both ends of the first listed member of the open profile; the walk of the side is assumed to go towards the stored start of that member"
        )));
    }
    if charge_chains && (assumed.shared || assumed.separate) {
        losses.push(SolidEdgeLossCode::FeatureOpenProfileSideAssumed.note(format!(
            "feature object {object:#x}: the feature has several open chains; its side is assumed to select the material of each chain"
        )));
    }
    target.extend(options);
}

/// The side of an open profile, and the parts of it that are assumed.
pub(super) fn read(
    ir: &CadIr,
    cluster: &Cluster<'_>,
    types: &TypeTable,
    object: &Object<'_>,
    end: usize,
    profiles: &[u32],
    run: &ProfileRun<'_>,
) -> Result<(BTreeMap<CodecName, NativeOption>, Assumed), String> {
    let mut options = BTreeMap::new();
    let Some(open) = open_chain(ir, cluster, types, profiles)? else {
        return Ok((options, Assumed::default()));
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
    let stored_right = is(value, 2.0);
    if !stored_right && !is(value, 1.0) {
        return Err("the open-profile side value is not 1 or 2".into());
    }
    // Several open profiles of a cutout remove their left for both values (§6.2).
    let right = stored_right && !(run.cut && open.assumed.separate);
    let side = if right == open.reverse { LEFT } else { RIGHT };
    let key = CodecName::new(&cadmpeg_ir::codec_id!("solidedge"), KEY)
        .ok_or("invalid open-profile side key")?;
    let text = NonBlankString::new(side.to_owned()).ok_or("empty open-profile side token")?;
    options.insert(key, NativeOption::Text(Dimension::Literal(text)));
    Ok((options, open.assumed))
}

#[cfg(test)]
mod tests {
    use super::*;
    use cadmpeg_ir::math::Point2;
    use cadmpeg_ir::units::FinitePoint2;

    fn one(reverse: bool) -> OpenSide {
        OpenSide {
            reverse,
            assumed: Assumed::default(),
        }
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
            (vec![line(3, a, b), line(1, b, c), line(2, c, d)], false),
        ] {
            assert_eq!(side_of(&curves, false, &[]), Ok(Some(one(expected))));
        }
    }

    #[test]
    fn a_first_member_inside_the_chain_has_an_assumed_walk() {
        let [a, b, c, d] = [[0., 0.], [1., 0.], [2., 1.], [3., 1.]];
        for curves in [
            [line(2, b, c), line(3, c, d), line(1, a, b)],
            [line(1, b, c), line(2, a, b), line(3, c, d)],
        ] {
            let side = side_of(&curves, false, &[]).unwrap().unwrap();
            assert!(side.reverse && side.assumed.walk);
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
        assert!(curve_ends(&spline).is_err());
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
