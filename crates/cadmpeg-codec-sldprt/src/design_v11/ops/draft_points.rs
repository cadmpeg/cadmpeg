// SPDX-License-Identifier: Apache-2.0
//! What the points of a draft dimension show of the sense of an extrude's draft.
//!
//! One point lies on the profile, one from it along the travel, and one from it along the wall.
//! The wall lies off the travel at a right angle to the curve of the profile: towards the inside
//! of the profile where the draft narrows it, and away from it where the draft widens it. Where the
//! stated profile does not reach the point, the one bounded side of the curve of the sketch counts
//! as the inside.

use std::collections::HashMap;
use std::f64::consts::TAU;

use cadmpeg_ir::design::ids::{SketchEntityId, SketchId};
use cadmpeg_ir::design::ops::sketch::PlanarCurve;
use cadmpeg_ir::design::options::ProfileRef;
use cadmpeg_ir::design::regions::{Arrangement, Face};
use cadmpeg_ir::math::{Point2, Point3};
use cadmpeg_ir::scalar::UnitVector3;
use cadmpeg_ir::topology::parallel;

use super::Reader;
use crate::sole;
use crate::stored::millimetres;

const EPS_ALONG_SINE: f64 = 1.0e-6;
const EPS_ON_CURVE: f64 = 1.0e-3;
/// The most that a wall leans along the curve that it stands on.
const WALL_LEAN_MAX: f64 = 0.2;

/// Whether the draft `name` of the extrude narrows `profile` along `travel`.
pub(super) fn narrows(
    reader: &Reader<'_>,
    sketch: &SketchId,
    profile: &ProfileRef,
    name: &str,
    travel: UnitVector3,
) -> Option<bool> {
    let context = reader.context;
    let points = context.read.draft_points(reader.record, name);
    if points.is_empty() {
        return None;
    }
    let (origin, normal, u_axis) = context.stored.get(sketch)?.frame?;
    let (origin, u_axis) = (origin.get(), u_axis.get());
    let v_axis = normal.get().cross(u_axis);
    let solved = (context.entities.iter()).filter(|entity| entity.sketch == *sketch);
    let curves = solved
        .filter_map(|entity| Some((&entity.id, entity.definition.solved_curve()?)))
        .collect::<HashMap<_, _>>();
    let arrangement = Arrangement::new(context.entities, sketch).ok()?;
    let faces = arrangement.faces().ok()?.faces();
    let taken = arrangement.taken(profile).unwrap_or_default();
    let inner = left_of_uses(faces, taken.iter().flatten().copied());
    let bounded = left_of_uses(faces, 0..faces.len());
    let shown = points.into_iter().map(|points| {
        let [along, wall, foot] = [points.travel, points.wall, points.profile]
            .map(|point| Some(millimetres(point)?.get()));
        let foot = foot?;
        let up = UnitVector3::normalized(Point3::vector_from(along?, foot))?;
        parallel::directions(travel, up, EPS_ALONG_SINE)
            .filter(|_| up.as_raw().dot(*travel.as_raw()) > 0.0)?;
        let planar = |vector: cadmpeg_ir::math::Vector3| [vector.dot(u_axis), vector.dot(v_axis)];
        let [u, v] = planar(foot.vector_from(origin));
        let [across, over] = planar(Point3::vector_from(wall?, foot));
        let reach = across.hypot(over);
        (reach > 0.0).then_some(())?;
        let (foot, wall) = (Point2::new(u, v), [across / reach, over / reach]);
        inwards(&curves, &inner, foot, wall).or_else(|| inwards(&curves, &bounded, foot, wall))
    });
    sole::unanimous(shown)?
}

/// For each curve that bounds `region` on one side, whether the region lies to the left of the curve
/// as it runs.
fn left_of_uses(
    faces: &[Face],
    region: impl Iterator<Item = usize>,
) -> HashMap<SketchEntityId, bool> {
    let mut sides = HashMap::<SketchEntityId, [bool; 2]>::new();
    for Face { outer, holes, .. } in region.filter_map(|face| faces.get(face)) {
        for usage in std::iter::once(outer).chain(holes).flatten() {
            sides.entry(usage.entity.clone()).or_default()[usize::from(usage.reversed)] = true;
        }
    }
    sides
        .into_iter()
        .filter_map(|(entity, [along, against])| (along != against).then_some((entity, along)))
        .collect()
}

/// Whether the unit direction `wall` at `foot` runs into the profile, by the curves through `foot`
/// that it stands on.
fn inwards(
    curves: &HashMap<&SketchEntityId, &PlanarCurve>,
    inner: &HashMap<SketchEntityId, bool>,
    foot: Point2,
    wall: [f64; 2],
) -> Option<bool> {
    let met = inner.iter().filter_map(|(entity, &left)| {
        let [across, over] = tangent_at(curves.get(entity)?, foot)?;
        let along = across * wall[0] + over * wall[1];
        let to_left = across * wall[1] - over * wall[0];
        (along.abs() <= WALL_LEAN_MAX).then_some((to_left > 0.0) == left)
    });
    sole::unanimous(met)
}

/// The unit direction in which a line, circle, arc or ellipse runs through `point`.
fn tangent_at(curve: &PlanarCurve, point: Point2) -> Option<[f64; 2]> {
    let unit = |[u, v]: [f64; 2]| {
        let size = u.hypot(v);
        (size > 0.0).then(|| [u / size, v / size])
    };
    match curve {
        PlanarCurve::Line { start, end } => {
            let (start, end) = (start.get(), end.get());
            let run = [end.u - start.u, end.v - start.v];
            let direction = unit(run)?;
            let to = [point.u - start.u, point.v - start.v];
            let along = direction[0] * to[0] + direction[1] * to[1];
            let off = direction[0] * to[1] - direction[1] * to[0];
            let within = (-EPS_ON_CURVE..=run[0].hypot(run[1]) + EPS_ON_CURVE).contains(&along);
            (within && off.abs() <= EPS_ON_CURVE).then_some(direction)
        }
        PlanarCurve::Circle { center, radius } | PlanarCurve::Arc { center, radius, .. } => {
            let center = center.get();
            let to = [point.u - center.u, point.v - center.v];
            let on = (to[0].hypot(to[1]) - radius.get()).abs() <= EPS_ON_CURVE
                && match curve {
                    PlanarCurve::Arc { start, end, .. } => {
                        let slack = EPS_ON_CURVE / radius.get();
                        let past = |from: f64, to: f64| (to - from).rem_euclid(TAU);
                        let sweep = past(start.get(), end.get());
                        past(start.get() - slack, to[1].atan2(to[0])) <= sweep + 2.0 * slack
                    }
                    _ => true,
                };
            let [u, v] = unit(to)?;
            on.then_some([-v, u])
        }
        PlanarCurve::Ellipse {
            center,
            major,
            radii: [long, short],
            range,
        } => {
            let (center, major) = (center.get(), major.get());
            let (long, short) = (long.get(), short.get());
            let to = [point.u - center.u, point.v - center.v];
            let [x, y] = [
                to[0] * major[0] + to[1] * major[1],
                to[1] * major[0] - to[0] * major[1],
            ];
            let at = (y / short).atan2(x / long);
            let off = (long * at.cos() - x).hypot(short * at.sin() - y);
            let slack = EPS_ON_CURVE / short;
            let within = range.is_none_or(|[start, end]| {
                (at - start.get() + slack).rem_euclid(TAU) <= end.get() - start.get() + 2.0 * slack
            });
            (off <= EPS_ON_CURVE && within).then_some(())?;
            let [across, over] = [-long * at.sin(), short * at.cos()];
            unit([
                across * major[0] - over * major[1],
                across * major[1] + over * major[0],
            ])
        }
        _ => None,
    }
}
