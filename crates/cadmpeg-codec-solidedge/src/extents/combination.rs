// SPDX-License-Identifier: Apache-2.0
//! The settled cutout region rules of §5.3.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::design::construction::FrameValue;
use cadmpeg_ir::design::ids::SketchEntityId;
use cadmpeg_ir::design::ops::sketch::{EntityDefinition, Planar, PlanarCurve, SketchEntity};
use cadmpeg_ir::design::regions::Arrangement;
use cadmpeg_ir::math::{Point2, Vector3};
use cadmpeg_ir::scalar::Angle;
use cadmpeg_ir::units::FinitePoint2;

use crate::psm::{Cluster, TypeTable};
use crate::sketches::{profile_frame, profile_is_closed_complete, profile_side_curves, sketch_id};

const EPS_PARALLEL_SINE: f64 = 1e-9;
const EPS_COPLANAR_MM: f64 = 1e-5;

pub(super) fn settled(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    function: &str,
    profiles: &[u32],
) -> bool {
    function == "JMCutoutFunction" && classify(cluster, types, profiles).unwrap_or(false)
}

fn classify(cluster: &Cluster<'_>, types: &TypeTable, profiles: &[u32]) -> Option<bool> {
    let base = profile_frame(cluster, types, *profiles.first()?)?;
    let sketch = sketch_id(*profiles.first()?);
    let mut curves = Vec::new();
    let mut profile_of = BTreeMap::new();
    for (index, profile) in profiles.iter().enumerate() {
        if !profile_is_closed_complete(cluster, types, *profile) {
            return None;
        }
        let frame = profile_frame(cluster, types, *profile)?;
        let normal = Vector3::from(frame.z_axis);
        let base_normal = Vector3::from(base.z_axis);
        let offset = frame.origin.get().vector_from(base.origin.get());
        if normal.cross(base_normal).norm() > EPS_PARALLEL_SINE
            || offset.dot(base_normal).abs() > EPS_COPLANAR_MM
        {
            return None;
        }
        let own = profile_side_curves(cluster, types, *profile).ok()?;
        if own.unread {
            return None;
        }
        for (member, curve) in own.curves {
            if matches!(curve, PlanarCurve::Point(_)) {
                continue;
            }
            let id = SketchEntityId::compose(
                &cadmpeg_ir::identity_namespace!("solidedge", "model", "sketch_entity"),
                cadmpeg_ir::ids::IdentityKey::from(*profile).dash(member),
            );
            profile_of.insert(id.clone(), index);
            curves.push(SketchEntity::<Planar> {
                id,
                sketch: sketch.clone(),
                definition: EntityDefinition::Free(in_frame(curve, &frame, &base)?),
                roles: Vec::new(),
                construction: Some(false),
                centerline: None,
                native: None,
                native_options: BTreeMap::new(),
                source_settings: BTreeMap::new(),
                native_ref: None,
            });
        }
    }
    let arranged = |index: Option<usize>| {
        curves
            .iter()
            .filter(|entity| index.is_none_or(|index| profile_of.get(&entity.id) == Some(&index)))
            .cloned()
            .collect::<Vec<_>>()
    };
    for index in 0..profiles.len() {
        let own = arranged(Some(index));
        let arrangement = Arrangement::new(&own, &sketch).ok()?;
        if arrangement.whole_loops()?.len() != 1 || arrangement.faces().ok()?.pinched_outside() {
            return None;
        }
    }
    let all = arranged(None);
    let arrangement = Arrangement::new(&all, &sketch).ok()?;
    let faces = arrangement.faces().ok()?;
    if faces.pinched_outside() {
        return None;
    }
    if let Some(loops) = arrangement.whole_loops() {
        let mut owners = BTreeSet::new();
        for entry in &loops {
            let own = entry
                .uses
                .iter()
                .map(|part| profile_of.get(&part.entity).copied())
                .collect::<Option<BTreeSet<_>>>()?;
            if own.len() != 1 || !owners.insert(own) {
                return None;
            }
            let levels =
                std::iter::successors(Some(entry), |entry| entry.parent.map(|at| &loops[at])).count();
            if levels > 3 {
                return None;
            }
        }
        return Some(owners.len() == profiles.len());
    }
    Some(
        profiles.len() == 2
            && faces.faces().len() == 3
            && faces.faces().iter().all(|face| {
                !face.pinched
                    && face.open.is_empty()
                    && face.holes.is_empty()
                    && face.outer.iter().all(|part| !part.doubled)
            }),
    )
}

fn in_frame(curve: PlanarCurve, from: &FrameValue, to: &FrameValue) -> Option<PlanarCurve> {
    let x = Vector3::from(to.x_axis);
    let y = Vector3::from(to.y_axis);
    let point = |point: FinitePoint2| {
        let delta = from.model_point(point.get()).vector_from(to.origin.get());
        FinitePoint2::new(Point2::new(delta.dot(x), delta.dot(y)))
    };
    let angle = |angle: Angle| {
        let (sin, cos) = angle.get().sin_cos();
        let direction =
            Vector3::from(from.x_axis).scale(cos) + Vector3::from(from.y_axis).scale(sin);
        Angle::new(direction.dot(y).atan2(direction.dot(x)))
    };
    Some(match curve {
        PlanarCurve::Line { start, end } => PlanarCurve::Line {
            start: point(start)?,
            end: point(end)?,
        },
        PlanarCurve::Circle { center, radius } => PlanarCurve::Circle {
            center: point(center)?,
            radius,
        },
        PlanarCurve::Arc {
            center,
            radius,
            start,
            end,
        } => {
            let mut angles = [angle(start)?, angle(end)?];
            if Vector3::from(from.z_axis).dot(Vector3::from(to.z_axis)) < 0.0 {
                angles.swap(0, 1);
            }
            PlanarCurve::Arc {
                center: point(center)?,
                radius,
                start: angles[0],
                end: angles[1],
            }
        }
        _ => return None,
    })
}

#[cfg(test)]
mod tests;
