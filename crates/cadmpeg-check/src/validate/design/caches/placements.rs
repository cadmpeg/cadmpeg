// SPDX-License-Identifier: Apache-2.0
//! Caches of a placement that in-IR arithmetic decides (part 10, Caches):
//! a `Transformation`'s `resolved` against its composed steps, a
//! `Place.placement`'s `resolved` with `Place.scale` against
//! `Occurrence.transform` (D56), a mirror result's `Occurrence.transform`
//! against its seed's placement reflected across the plane, and an ordered
//! container's `placement` against the `Body.transform` of its bodies. Each
//! is compared within the document's linear and angular tolerances, and
//! each disagreement is a Warning.
//!
//! A step, a factor, or a reference whose value the IR holds only through a
//! parameter, a construction with no `resolved`, a kernel, or a state is not
//! composed, and the cache that needs it is not checked.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, BTreeSet};

use super::super::ops::picks;
use super::super::warning;
use cadmpeg_ir::design::construction::FrameValue;
use cadmpeg_ir::design::container::Container;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::assembly::{
    mirrored_placement, MirrorComponents, Place, PlacementBase,
};
use cadmpeg_ir::design::ops::body::{ScaleFactors, TransformStep, Transformation};
use cadmpeg_ir::design::refs::Member;
use cadmpeg_ir::design::selection::{PickContext, PickTarget, StepRef};
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::queries::design::DesignRecords;
use cadmpeg_ir::report::check::Finding;
use cadmpeg_ir::transform::{Transform, Turn};

#[derive(Clone, Copy)]
struct Within {
    linear: f64,
    angular: f64,
}

impl Within {
    fn agree(self, cached: Transform, composed: Transform) -> bool {
        cached.agrees_with(composed, self.linear, self.angular)
    }
}

pub(super) fn check_placements(index: &DesignRecords<'_>, findings: &mut Vec<Finding>) {
    let tolerances = index.ir.tolerances;
    let within = Within {
        linear: tolerances.linear.get(),
        angular: tolerances.angular.get(),
    };
    let occurrences: BTreeMap<&str, Option<Transform>> = index
        .ir
        .model
        .occurrences
        .iter()
        .map(|occurrence| (occurrence.id.as_str(), occurrence.transform))
        .collect();
    let prototypes: BTreeMap<&str, &str> = index
        .ir
        .model
        .occurrences
        .iter()
        .map(|occurrence| (occurrence.id.as_str(), occurrence.prototype.as_str()))
        .collect();
    for (holder, _, definition) in index.ir.design.feature_definitions() {
        match &definition.operation {
            FeatureOperation::TransformBodies(transform) => {
                check_transformation(holder, &transform.transformation, within, findings);
            }
            FeatureOperation::MoveFaces(moved) => {
                check_transformation(holder, &moved.transformation, within, findings);
            }
            FeatureOperation::Place(place) => {
                check_place(holder, place, &occurrences, within, findings);
            }
            FeatureOperation::MirrorComponents(mirror) => {
                check_mirror(holder, mirror, &occurrences, &prototypes, within, findings);
            }
            _ => {}
        }
    }
    check_containers(index, within, findings);
}

fn check_transformation(
    holder: &str,
    transformation: &Transformation,
    within: Within,
    findings: &mut Vec<Finding>,
) {
    let Some(resolved) = transformation.resolved else {
        return;
    };
    let mut composed = Transform::identity();
    for step in &transformation.steps {
        let Some(step) = step_transform(step) else {
            return;
        };
        let Ok(next) = step.compose(composed) else {
            return;
        };
        composed = next;
    }
    if !within.agree(resolved, composed) {
        warning(
            findings,
            holder,
            cadmpeg_ir::rule!(
                "design.transformation-resolved-not-steps-composed",
                "a Transformation's resolved is not its steps composed, {:?}",
                composed.affine_rows()
            ),
        );
    }
}

fn step_transform(step: &TransformStep) -> Option<Transform> {
    match step {
        TransformStep::Translate {
            direction,
            distance,
        } => {
            let direction = direction.resolved.map(Vector3::from)?;
            translation(direction.scale(distance.as_ref()?.literal()?.get()))
        }
        TransformStep::Components {
            frame: Some(frame),
            delta,
        } => {
            let frame = frame.resolved.as_ref()?;
            let [x, y, z] = [
                delta[0].as_ref()?.literal()?.get(),
                delta[1].as_ref()?.literal()?.get(),
                delta[2].as_ref()?.literal()?.get(),
            ];
            let (vx, vy, vz) = (
                Vector3::from(frame.x_axis).scale(x),
                Vector3::from(frame.y_axis).scale(y),
                Vector3::from(frame.z_axis).scale(z),
            );
            translation(Vector3::new(
                vx.x + vy.x + vz.x,
                vx.y + vy.y + vz.y,
                vx.z + vy.z + vz.z,
            ))
        }
        TransformStep::PointToPoint { from, to } => {
            translation(to.resolved?.get().vector_from(from.resolved?.get()))
        }
        TransformStep::Rotate { axis, angle } => {
            let axis = axis.resolved.as_ref()?;
            Turn::new(axis.direction, angle.as_ref()?.literal()?.get())
                .transform(axis.origin.get())
                .map(Transform::from)
        }
        TransformStep::FrameToFrame { from, to } => {
            let from = from.resolved.as_ref()?.to_transform();
            let to = to.resolved.as_ref()?.to_transform();
            to.compose(from.try_inverse_affine().ok()?).ok()
        }
        TransformStep::Fixed(transform) => Some(*transform),
        TransformStep::Components { frame: None, .. }
        | TransformStep::Scale { .. }
        | TransformStep::Constrained { .. }
        | TransformStep::Native(_) => None,
    }
}

fn check_place(
    holder: &str,
    place: &Place,
    occurrences: &BTreeMap<&str, Option<Transform>>,
    within: Within,
    findings: &mut Vec<Finding>,
) {
    if place.base != Some(PlacementBase::Parent) {
        return;
    }
    let Some(placement) = place
        .placement
        .as_ref()
        .and_then(|placement| placement.resolved.as_ref())
        .map(FrameValue::to_transform)
    else {
        return;
    };
    let Some(Some(transform)) = occurrences.get(place.occurrence.as_str()) else {
        return;
    };
    let composed = match &place.scale {
        None => placement,
        Some(scale) => {
            let Some(scale) = scale_transform(scale) else {
                return;
            };
            let Ok(composed) = placement.compose(scale) else {
                return;
            };
            composed
        }
    };
    if !within.agree(*transform, composed) {
        warning(
            findings,
            holder,
            cadmpeg_ir::rule!(
                "design.transform-occurrence-not-place-placement-resolved",
                "the transform of occurrence {} is not its Place.placement's resolved composed with its scale",
                place.occurrence.as_str()
            ),
        );
    }
}

fn check_mirror(
    holder: &str,
    mirror: &MirrorComponents,
    occurrences: &BTreeMap<&str, Option<Transform>>,
    prototypes: &BTreeMap<&str, &str>,
    within: Within,
    findings: &mut Vec<Finding>,
) {
    let Some(plane) = &mirror.plane.resolved else {
        return;
    };
    let Some(seeds) = picks::named(&mirror.seeds) else {
        return;
    };
    for (seed, result) in seeds.iter().zip(&mirror.results) {
        let (PickTarget::Component, Some(PickContext::Occurrence(path))) =
            (&seed.target, &seed.context)
        else {
            continue;
        };
        let [step] = path.0.as_slice() else {
            continue;
        };
        let StepRef::Occurrence(seed_occurrence) = &step.occurrence else {
            continue;
        };
        if result.orientation.is_none()
            && prototypes.get(seed_occurrence.as_str())
                != prototypes.get(result.occurrence.as_str())
        {
            continue;
        }
        let (Some(Some(seed_transform)), Some(Some(transform))) = (
            occurrences.get(seed_occurrence.as_str()),
            occurrences.get(result.occurrence.as_str()),
        ) else {
            continue;
        };
        let Some(placement) = mirrored_placement(
            plane,
            result.orientation.as_ref(),
            *seed_transform,
            *transform,
        ) else {
            continue;
        };
        if !within.agree(*transform, placement) {
            warning(
                findings,
                holder,
                cadmpeg_ir::rule!(
                    "design.transform-mirror-result-not-seed-placement",
                    "the transform of mirror result {} is not its seed's placement reflected across the plane",
                    result.occurrence.as_str()
                ),
            );
        }
    }
}

fn check_containers(index: &DesignRecords<'_>, within: Within, findings: &mut Vec<Finding>) {
    let ir = index.ir;
    let placed: BTreeSet<_> = ir.model.occurrences.iter().map(|o| &o.prototype).collect();
    let mut definitions = BTreeSet::new();
    let mut owners = BTreeMap::new();
    for definition in &ir.model.product_definitions {
        if placed.contains(&definition.id) || !definitions.insert(&definition.id) {
            continue;
        }
        for body in &definition.bodies {
            owners
                .entry(body)
                .or_insert_with(BTreeSet::new)
                .insert(&definition.id);
        }
    }
    let mut transforms = BTreeMap::new();
    for body in &ir.geometry.bodies {
        if let Some(transform) = body.transform {
            for &owner in owners.get(&body.id).into_iter().flatten() {
                transforms
                    .entry(owner)
                    .or_insert_with(Vec::new)
                    .push((&body.id, transform));
            }
        }
    }
    for container in &ir.design.containers {
        let Container::Ordered {
            id,
            members,
            placement: Some(placement),
            ..
        } = container
        else {
            continue;
        };
        let Some(resolved) = placement.resolved.as_ref().map(FrameValue::to_transform) else {
            continue;
        };
        let mut components = members.iter().filter_map(|member| match member {
            Member::Feature(feature) => index.features.get(feature.as_str())?.component.as_ref(),
            Member::Container(_) => None,
        });
        let Some(component) = components.next() else {
            continue;
        };
        if components.any(|other| other != component) {
            continue;
        }
        for &(body_id, transform) in transforms.get(component).into_iter().flatten() {
            if !within.agree(transform, resolved) {
                warning(
                    findings,
                    id.as_str(),
                    cadmpeg_ir::rule!(
                        "design.body-does-not-container-placement-transform",
                        "body {} does not have the container's placement as its transform",
                        body_id.as_str()
                    ),
                );
            }
        }
    }
}

fn translation(by: Vector3) -> Option<Transform> {
    Transform::affine([
        [1.0, 0.0, 0.0, by.x],
        [0.0, 1.0, 0.0, by.y],
        [0.0, 0.0, 1.0, by.z],
    ])
}

fn scale_transform(scale: &ScaleFactors) -> Option<Transform> {
    let [x, y, z] = match scale {
        ScaleFactors::Uniform(factor) => {
            let factor = factor.literal()?.get();
            [factor; 3]
        }
        ScaleFactors::PerAxis {
            factors,
            frame: None,
        } => [
            factors[0].as_ref()?.literal()?.get(),
            factors[1].as_ref()?.literal()?.get(),
            factors[2].as_ref()?.literal()?.get(),
        ],
        ScaleFactors::PerAxis { frame: Some(_), .. } => return None,
    };
    Transform::affine([[x, 0.0, 0.0, 0.0], [0.0, y, 0.0, 0.0], [0.0, 0.0, z, 0.0]])
}

#[cfg(test)]
mod tests;
