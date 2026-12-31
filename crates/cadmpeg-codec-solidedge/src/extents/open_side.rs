// SPDX-License-Identifier: Apache-2.0
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::names::CodecName;
use cadmpeg_ir::design::ops::sketch::SketchPlane;
use cadmpeg_ir::design::options::{NativeOption, NativeOptions};
use cadmpeg_ir::design::regions::chains::{chains, Chain};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::report::loss::LossNote;

use super::limit_order::OpenChain;
use super::{
    multi_profile_slots, Cluster, Dimension, FeatureSlots, FrameValue, Object, PlanarCurve,
    ProfileRun, SketchId, TypeTable,
};
use crate::loss::SolidEdgeLossCode;
use crate::sketches::current_members::curve_ends;
use crate::sketches::member_chain::{joints, orient_open_chain, ChainAnchor};
use crate::slots::is;
use crate::slots::ScalarSlot::Double;

const KEY: &str = "open-profile-side";
const LEFT: &str = "left";
const RIGHT: &str = "right";

#[derive(Debug, Clone, Copy, PartialEq)]
struct OpenSide {
    reverse: bool,
    assumed: Assumed,
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(super) struct Assumed {
    pub(super) walk: bool,
    pub(super) shared: bool,
    pub(super) separate: bool,
}

impl OpenSide {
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

/// What the profiles of a feature state about an open profile.
#[derive(Debug, Default)]
pub(super) struct OpenProfile {
    options: BTreeMap<CodecName, NativeOption>,
    assumed: Assumed,
    /// The open chains. A closed profile has none.
    pub(super) chains: Vec<OpenChain>,
    /// Whether the feature works on the right of the walk of each chain.
    /// `None` where the side is an assumption.
    pub(super) right: Option<bool>,
}

fn chain_side(
    curves: &[(u32, PlanarCurve)],
    unread: bool,
    clockwise: &BTreeSet<u32>,
    written: &[u32],
) -> Result<Option<(OpenSide, Vec<OpenChain>)>, String> {
    let mut unread = unread;
    let mut members = Vec::new();
    let mut ends = Vec::new();
    for (key, curve) in curves {
        match curve_ends(curve) {
            Ok(Some(pair)) => {
                members.push((*key, curve));
                ends.push(pair);
            }
            Ok(None) => {}
            Err(()) => unread = true,
        }
    }
    let joints = joints(ends);
    let mut found = chains(&joints);
    // Closed loops that touch meet each joint an even number of times.
    found.retain(|chain| match chain {
        Chain::Closed(_) => false,
        Chain::Open(_) => true,
        Chain::Branched(part) => {
            let mut at = part.iter().flat_map(|i| joints[*i]).collect::<Vec<_>>();
            at.sort_unstable();
            at.chunk_by(|a, b| a == b)
                .any(|at| !at.len().is_multiple_of(2))
        }
    });
    if found.is_empty() {
        return Ok(None);
    }
    if unread {
        return Err("a profile member does not read, so the profile can be open".into());
    }
    let member_keys: Vec<u32> = members.iter().map(|(key, _)| *key).collect();
    let drawn: Vec<PlanarCurve> = members
        .iter()
        .map(|(key, curve)| {
            let mut curve = (*curve).clone();
            if clockwise.contains(key) {
                crate::sketches::exchange_ends(&mut curve);
            }
            curve
        })
        .collect();
    let mut open_chains = Vec::new();
    let mut result = None;
    for chain in found {
        let Chain::Open(links) = chain else {
            return Err("profile members branch at an endpoint".into());
        };
        let orientation = orient_open_chain(&links, &member_keys, written, clockwise)?;
        open_chains.push(OpenChain::new(&links, orientation.against_links, &drawn));
        let settled = links.iter().all(|link| {
            matches!(
                members[link.curve].1,
                PlanarCurve::Line { .. }
                    | PlanarCurve::Arc { .. }
                    | PlanarCurve::Ellipse { .. }
                    | PlanarCurve::Nurbs(_)
            )
        });
        let side = OpenSide {
            reverse: orientation.reverse,
            assumed: Assumed {
                walk: !settled || orientation.anchor == ChainAnchor::Interior,
                shared: result.is_some(),
                separate: false,
            },
        };
        result = Some(
            side.join(result)
                .ok_or("separate open chains select different sides")?,
        );
    }
    Ok(result.map(|side| (side, open_chains)))
}

fn open_chain(
    ir: &CadIr,
    cluster: &Cluster<'_>,
    types: &TypeTable,
    profiles: &[u32],
) -> Result<Option<(OpenSide, Vec<OpenChain>)>, String> {
    let mut order = Vec::new();
    let mut grouped = BTreeMap::<SketchId, Vec<u32>>::new();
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
    let mut open_chains = Vec::new();
    let mut merge_profiles = |profiles: &[u32], sketch: Option<&SketchId>| -> Result<(), String> {
        let mut curves = Vec::new();
        let mut seen = BTreeSet::new();
        let mut unread = false;
        let mut clockwise = BTreeSet::new();
        let mut pairs = Vec::new();
        for profile in profiles {
            let Ok(crate::sketches::ProfileSideCurves {
                curves: profile_curves,
                unread: profile_unread,
                clockwise: profile_cw,
            }) = crate::sketches::profile_side_curves(cluster, types, *profile)
            else {
                continue;
            };
            unread |= profile_unread;
            for (key, curve) in profile_curves {
                if !seen.insert(key) {
                    continue;
                }
                if profile_cw.contains(&key) {
                    clockwise.insert(key);
                }
                pairs.push((*profile, key));
                curves.push((key, curve));
            }
        }
        let written = match sketch {
            Some(sketch) => crate::sketches::written_in_sketch(ir, sketch, &pairs),
            None => {
                crate::sketches::written_members(ir, profiles[0], curves.iter().map(|(k, _)| *k))
            }
        };
        if let Some((mut side, found)) = chain_side(&curves, unread, &clockwise, &written)? {
            let frame = sketch.and_then(|id| sketch_frame(ir, id));
            for mut chain in found {
                chain.frame.clone_from(&frame);
                open_chains.push(chain);
            }
            side.assumed.separate = result.is_some();
            result = Some(
                side.join(result)
                    .ok_or("open profiles select different sides")?,
            );
        }
        Ok(())
    };
    for sketch in order {
        merge_profiles(&grouped[&sketch], Some(&sketch))?;
    }
    for profile in ungrouped {
        merge_profiles(&[profile], None)?;
    }
    Ok(result.map(|side| (side, open_chains)))
}

fn sketch_frame(ir: &CadIr, id: &SketchId) -> Option<FrameValue> {
    let sketch = ir.design.sketches.iter().find(|sketch| sketch.id == *id)?;
    match &sketch.plane {
        SketchPlane::Placed(plane) => plane.resolved.clone(),
        SketchPlane::Block => None,
    }
}

/// State the side that [`read`] gives on the native options `target` of a
/// feature, and charge its assumptions or its absence (§6.2). `charge_chains`
/// says that the material of several chains is an assumption for the feature.
/// Return whether the feature states an open-profile side.
pub(super) fn state(
    side: Result<OpenProfile, String>,
    object: u32,
    charge_chains: bool,
    target: &mut NativeOptions,
    losses: &mut Vec<LossNote>,
) -> bool {
    let OpenProfile {
        options, assumed, ..
    } = match side {
        Ok(read) => read,
        Err(reason) => {
            losses.push(
                SolidEdgeLossCode::FeatureOpenProfileSideUnread
                    .note(format!("feature object {object:#x}: {reason}")),
            );
            return false;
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
    let stated = !options.is_empty();
    target.extend(options);
    stated
}

pub(super) fn read(
    ir: &CadIr,
    cluster: &Cluster<'_>,
    types: &TypeTable,
    object: &Object<'_>,
    end: usize,
    profiles: &[u32],
    run: &ProfileRun<'_>,
) -> Result<OpenProfile, String> {
    let Some((open, chains)) = open_chain(ir, cluster, types, profiles)? else {
        return Ok(OpenProfile::default());
    };
    if run.stored != run.profiles_read {
        return Err("not every profile reads".into());
    }
    let shift = super::extrude_profile_shift(run.stored)
        .and_then(|n| end.checked_add(n))
        .ok_or("profile-side offset overflows")?;
    let value = FeatureSlots::new(cluster, types, object, shift).scalar(
        multi_profile_slots::PROFILE_SIDE,
        "open-profile side",
        Double,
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
    let assumed = open.assumed;
    let side_assumed = assumed.walk || (!run.cut && (assumed.shared || assumed.separate));
    Ok(OpenProfile {
        options: BTreeMap::from([(key, NativeOption::Text(Dimension::Literal(text)))]),
        assumed,
        chains,
        right: (!side_assumed).then_some(right),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use cadmpeg_ir::math::Point2;
    use cadmpeg_ir::scalar::FinitePoint2;

    fn one(reverse: bool) -> OpenSide {
        OpenSide {
            reverse,
            assumed: Assumed::default(),
        }
    }

    fn side_of(
        curves: &[(u32, PlanarCurve)],
        unread: bool,
        clockwise: &[u32],
    ) -> Result<Option<OpenSide>, String> {
        let mut written = curves.iter().map(|(key, _)| *key).collect::<Vec<_>>();
        written.sort_unstable();
        let clockwise = clockwise.iter().copied().collect();
        let found = chain_side(curves, unread, &clockwise, &written)?;
        Ok(found.map(|(side, _)| side))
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

    #[test]
    fn free_end_elliptical_arc_does_not_assume_interior_walk() {
        use cadmpeg_ir::scalar::{Angle, PositiveLength};
        let point = |u, v| FinitePoint2::new(Point2 { u, v }).unwrap();
        let ellipse = PlanarCurve::Ellipse {
            center: point(0., 0.),
            major: cadmpeg_ir::scalar::UnitVector2::new([1., 0.]).unwrap(),
            radii: [
                PositiveLength::new(2.).unwrap(),
                PositiveLength::new(1.).unwrap(),
            ],
            range: Some([
                Angle::new(0.).unwrap(),
                Angle::new(std::f64::consts::FRAC_PI_2).unwrap(),
            ]),
        };
        let side = side_of(&[(1, ellipse)], false, &[]).unwrap().unwrap();
        assert!(
            !side.assumed.walk,
            "single elliptical arc must not set assumed.walk"
        );
    }
}
