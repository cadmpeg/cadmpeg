// SPDX-License-Identifier: Apache-2.0
//! Face witnesses in the input state after stored base geometry.

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::edit::state_view::ResolvedState;
use cadmpeg_ir::design::feature::{FeatureOperation, StoredOrigin};
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::refs::{EntityRef, Evaluated, Member, Position};
use cadmpeg_ir::design::selection::{Anchor, Members, PickTarget, Picked, Picks};
use cadmpeg_ir::document::Topology;

use cadmpeg_ir::geometry::{InlineSurface, SolvedSurfaceGeometry};
use cadmpeg_ir::ids::BodyId;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::units::Tolerances;
use cadmpeg_ir::CadIr;

use crate::loss::F3dLossCode;

pub(super) fn resolve(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    scope: &super::states::Scope,
    marks: &mut Vec<super::exactness::Mark>,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    for pair in scope.members.windows(2) {
        let [Member::Feature(base), Member::Feature(feature)] = pair else {
            continue;
        };
        let Some(bodies) = ir.design.features.iter().find_map(|found| {
            if &found.id != base {
                return None;
            }
            match &found.definition.operation {
                FeatureOperation::Stored {
                    bodies: Some(bodies),
                    origin: StoredOrigin::Base {},
                    ..
                } => Some(bodies.clone()),
                _ => None,
            }
        }) else {
            continue;
        };
        let Some(index) = ir.design.features.iter().position(|found| {
            &found.id == feature
                && matches!(&found.definition.operation, FeatureOperation::Thread(thread)
                if thread.face.at == Anchor::Input)
        }) else {
            continue;
        };
        let mut evaluations = ir.design.evaluations.iter().filter(|evaluation| {
            evaluation.scope == scope.definition
                && evaluation.of == Evaluated::State(Position::After(Member::Feature(base.clone())))
        });
        let state = match (evaluations.next(), evaluations.next()) {
            (Some(evaluation), None) => ir
                .resolved_evaluation_state(&evaluation.id, &ctx.policy().limits)
                .ok(),
            _ => None,
        };
        let FeatureOperation::Thread(thread) = &mut ir.design.features[index].definition.operation
        else {
            continue;
        };
        let Picks::Named(picks) = &mut thread.face.picks else {
            continue;
        };
        let mut updated = std::mem::take(picks).into_vec();
        for (position, pick) in updated.iter_mut().enumerate() {
            if !matches!(pick.target, PickTarget::Native { .. })
                || (pick.resolved.is_none()
                    && pick
                        .witness
                        .as_ref()
                        .and_then(|witness| witness.surface.as_ref())
                        .is_none())
            {
                continue;
            }
            ctx.charge_entities(1, "resolve F3D input face witness")?;
            if resolve_pick(
                pick,
                state.as_ref().map(ResolvedState::records),
                &bodies,
                &ir.tolerances,
                feature,
                losses,
            ) {
                marks.push(super::exactness::Mark {
                    owner: super::exactness::MarkOwner::Feature(feature.clone()),
                    field: format!("value.face.picks.value.{position}.resolved"),
                    exactness: cadmpeg_ir::Exactness::Inferred,
                });
            }
        }
        *picks = Members::new(updated).map_err(CodecError::malformed)?;
    }
    Ok(())
}

fn retain_resolved_witness(pick: &mut Picked, state: &Topology, bodies: &[BodyId]) {
    if pick
        .witness
        .as_ref()
        .is_some_and(|witness| witness.surface.is_some())
        || !matches!(pick.target, PickTarget::Native { .. })
    {
        return;
    }
    let Some(resolved) = &pick.resolved else {
        return;
    };
    let surfaces = resolved
        .iter()
        .map(|entity| {
            let EntityRef::Face(id) = entity else {
                return None;
            };
            let mut faces = state.faces.iter().filter(|face| face.id == *id);
            let face = faces.next()?;
            if faces.next().is_some() {
                return None;
            }
            let body = state
                .shells
                .iter()
                .find(|shell| shell.id == face.shell)
                .and_then(|shell| {
                    state
                        .regions
                        .iter()
                        .find(|region| region.id == shell.region)
                })
                .and_then(|region| state.bodies.iter().find(|body| body.id == region.body))?;
            if !bodies.contains(&body.id)
                || body.transform.is_some_and(|transform| {
                    transform != cadmpeg_ir::transform::Transform::identity()
                })
            {
                return None;
            }
            let mut surfaces = state
                .surfaces
                .iter()
                .filter(|surface| surface.id == face.surface);
            let surface = surfaces.next()?;
            if surfaces.next().is_some() {
                return None;
            }
            match surface.geometry.solved()? {
                SolvedSurfaceGeometry::Plane(value) => Some(InlineSurface::Plane(*value)),
                SolvedSurfaceGeometry::Cylinder(value) => Some(InlineSurface::Cylinder(*value)),
                SolvedSurfaceGeometry::Cone(value) => Some(InlineSurface::Cone(*value)),
                SolvedSurfaceGeometry::Sphere(value) => Some(InlineSurface::Sphere(*value)),
                SolvedSurfaceGeometry::Torus(value) => Some(InlineSurface::Torus(*value)),
                SolvedSurfaceGeometry::Nurbs(value) => Some(InlineSurface::Nurbs(value.clone())),
                SolvedSurfaceGeometry::Polygonal(value) => {
                    Some(InlineSurface::Polygonal(value.clone()))
                }
                _ => None,
            }
        })
        .collect::<Option<Vec<_>>>();
    let Some(surfaces) = surfaces else {
        return;
    };
    let Some(first) = surfaces.first() else {
        return;
    };
    if surfaces.iter().all(|surface| surface == first) {
        pick.witness.get_or_insert_with(Default::default).surface = Some(first.clone());
    }
}

fn resolve_pick(
    pick: &mut Picked,
    state: Option<&Topology>,
    bodies: &[BodyId],
    tolerances: &Tolerances,
    feature: &FeatureId,
    losses: &mut Vec<LossNote>,
) -> bool {
    if pick.resolved.is_some() {
        if let Some(state) = state {
            retain_resolved_witness(pick, state, bodies);
        }
        return false;
    }
    let Some(state) = state else {
        losses.push(F3dLossCode::FeatureDesignOperandNative.note(format!(
            "feature {feature}: the input face witness has no resolved state."
        )));
        return false;
    };
    let Some(witness) = pick
        .witness
        .as_ref()
        .and_then(|witness| witness.surface.as_ref())
    else {
        return false;
    };
    let mut considered = 0usize;
    let mut skipped = 0usize;
    let mut matching = 0usize;
    let mut matched = None;
    for face in &state.faces {
        let owner = state
            .shells
            .iter()
            .find(|shell| shell.id == face.shell)
            .and_then(|shell| {
                state
                    .regions
                    .iter()
                    .find(|region| region.id == shell.region)
            })
            .and_then(|region| state.bodies.iter().find(|body| body.id == region.body));
        let Some(body) = owner.filter(|body| bodies.contains(&body.id)) else {
            continue;
        };
        considered += 1;
        if body
            .transform
            .is_some_and(|transform| transform != cadmpeg_ir::transform::Transform::identity())
        {
            skipped += 1;
            continue;
        }
        let matches = state
            .surfaces
            .iter()
            .find(|surface| surface.id == face.surface)
            .and_then(|surface| surface.geometry.solved())
            .is_some_and(|surface| same_surface(witness, surface, tolerances));
        if matches {
            matching += 1;
            matched = Some(face.id.clone());
        }
    }
    if matching == 1 {
        pick.resolved = matched.map(|face| vec![EntityRef::Face(face)]);
        return pick.resolved.is_some();
    }
    let shared = if matching > 1 {
        format!("; {matching} faces share the witness carrier")
    } else {
        String::new()
    };
    losses.push(F3dLossCode::FeatureDesignOperandNative.note(format!(
        "feature {feature}: {considered} faces of base bodies considered, {skipped} skipped for placement, {matching} matching{shared}."
    )));
    false
}

fn same_surface(
    witness: &InlineSurface,
    surface: &SolvedSurfaceGeometry,
    tolerances: &Tolerances,
) -> bool {
    let linear = tolerances.linear.get();
    let angular = tolerances.angular.get().sin();
    match (witness, surface) {
        (InlineSurface::Cylinder(left), SolvedSurfaceGeometry::Cylinder(right)) => {
            let axis = Vector3::from(*left.frame().axis());
            axis.cross(Vector3::from(*right.frame().axis())).norm() <= angular
                && Point3::from(right.origin())
                    .vector_from(Point3::from(left.origin()))
                    .cross(axis)
                    .norm()
                    <= linear
                && (left.radius().get() - right.radius().get()).abs() <= linear
        }
        (InlineSurface::Plane(left), SolvedSurfaceGeometry::Plane(right)) => {
            let normal = Vector3::from(*left.frame().axis());
            normal.cross(Vector3::from(*right.frame().axis())).norm() <= angular
                && Point3::from(right.origin())
                    .vector_from(Point3::from(left.origin()))
                    .dot(normal)
                    .abs()
                    <= linear
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests;
