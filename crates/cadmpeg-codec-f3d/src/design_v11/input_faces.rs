// SPDX-License-Identifier: Apache-2.0
//! Face witnesses in the input state after stored base geometry.

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::evaluation::StateBase;
use cadmpeg_ir::design::feature::{FeatureOperation, StoredOrigin};
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::refs::{EntityRef, Evaluated, Member, Position};
use cadmpeg_ir::design::selection::{Anchor, Members, PickTarget, Picked, Picks};
#[cfg(test)]
use cadmpeg_ir::document::Topology;
use cadmpeg_ir::geometry::{InlineSurface, SolvedSurfaceGeometry, Surface};
use cadmpeg_ir::ids::BodyId;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::topology::{Body, Face, Region, Shell};
use cadmpeg_ir::units::Tolerances;
use cadmpeg_ir::CadIr;

use crate::history_records::fast_map::{FastBuildHasher, FastMap, FastSet};
use crate::loss::F3dLossCode;

pub(super) fn resolve(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    scope: &super::states::Scope,
    marks: &mut Vec<super::exactness::Mark>,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let mut updates = Vec::new();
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
        let FeatureOperation::Thread(thread) = &ir.design.features[index].definition.operation
        else {
            continue;
        };
        let Picks::Named(picks) = &thread.face.picks else {
            continue;
        };
        let needs_state = picks.as_slice().iter().any(|pick| {
            matches!(pick.target, PickTarget::Native { .. })
                && ((pick.resolved.is_some()
                    && pick
                        .witness
                        .as_ref()
                        .and_then(|witness| witness.surface.as_ref())
                        .is_none())
                    || (pick.resolved.is_none()
                        && pick
                            .witness
                            .as_ref()
                            .and_then(|witness| witness.surface.as_ref())
                            .is_some()))
        });
        let eval_index = if needs_state {
            let mut evaluations = ir
                .design
                .evaluations
                .iter()
                .enumerate()
                .filter(|(_, eval)| {
                    eval.scope == scope.definition
                        && eval.of
                            == Evaluated::State(Position::After(Member::Feature(base.clone())))
                });
            match (evaluations.next(), evaluations.next()) {
                (Some((eval_idx, _)), None) => Some(eval_idx),
                _ => None,
            }
        } else {
            None
        };
        updates.push((index, feature.clone(), bodies, eval_index));
    }
    if updates.is_empty() {
        return Ok(());
    }
    let mut resolver = updates
        .iter()
        .any(|(_, _, _, eval_index)| eval_index.is_some())
        .then(|| FaceStates::new(ir));
    let mut resolved_updates = Vec::with_capacity(updates.len());
    for (index, feature, bodies, eval_index) in updates {
        let state = eval_index.and_then(|idx| {
            resolver
                .as_mut()
                .and_then(|r| r.resolve(idx, ctx.policy().limits.max_state_chain_depth))
        });
        let FeatureOperation::Thread(thread) = &ir.design.features[index].definition.operation
        else {
            continue;
        };
        let Picks::Named(picks) = &thread.face.picks else {
            continue;
        };
        let mut updated = picks.clone().into_vec();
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
            if resolve_pick_indexed(
                pick,
                state.as_ref(),
                &bodies,
                &ir.tolerances,
                &feature,
                losses,
            ) {
                marks.push(super::exactness::Mark {
                    owner: super::exactness::MarkOwner::Feature(feature.clone()),
                    field: format!("value.face.picks.value.{position}.resolved"),
                    exactness: cadmpeg_ir::Exactness::Inferred,
                });
            }
        }
        resolved_updates.push((index, Members::new(updated).map_err(CodecError::malformed)?));
    }
    for (index, picks) in resolved_updates {
        if let FeatureOperation::Thread(thread) =
            &mut ir.design.features[index].definition.operation
        {
            thread.face.picks = Picks::Named(picks);
        }
    }
    Ok(())
}

/// 5-arena indexed view of a resolved evaluation state (`bodies`, `regions`,
/// `shells`, `faces`, `surfaces`).
struct FaceState<'a> {
    bodies: FastMap<&'a str, &'a Body>,
    regions: FastMap<&'a str, &'a Region>,
    shells: FastMap<&'a str, &'a Shell>,
    faces: Vec<&'a Face>,
    face_unique: FastMap<&'a str, Option<&'a Face>>,
    surfaces: FastMap<&'a str, Option<&'a Surface>>,
}

impl<'a> FaceState<'a> {
    #[cfg(test)]
    fn from_topology(topology: &'a Topology) -> Self {
        let mut bodies =
            FastMap::with_capacity_and_hasher(topology.bodies.len(), FastBuildHasher::default());
        for body in &topology.bodies {
            bodies.insert(body.id.as_str(), body);
        }
        let mut regions =
            FastMap::with_capacity_and_hasher(topology.regions.len(), FastBuildHasher::default());
        for region in &topology.regions {
            regions.insert(region.id.as_str(), region);
        }
        let mut shells =
            FastMap::with_capacity_and_hasher(topology.shells.len(), FastBuildHasher::default());
        for shell in &topology.shells {
            shells.insert(shell.id.as_str(), shell);
        }
        let mut faces = Vec::with_capacity(topology.faces.len());
        let mut face_unique =
            FastMap::with_capacity_and_hasher(topology.faces.len(), FastBuildHasher::default());
        for face in &topology.faces {
            faces.push(face);
            face_unique
                .entry(face.id.as_str())
                .and_modify(|slot| *slot = None)
                .or_insert(Some(face));
        }
        let mut surfaces =
            FastMap::with_capacity_and_hasher(topology.surfaces.len(), FastBuildHasher::default());
        for surface in &topology.surfaces {
            surfaces
                .entry(surface.id.as_str())
                .and_modify(|slot| *slot = None)
                .or_insert(Some(surface));
        }
        Self {
            bodies,
            regions,
            shells,
            faces,
            face_unique,
            surfaces,
        }
    }

    fn owner_body(&self, face: &Face) -> Option<&'a Body> {
        let shell = self.shells.get(face.shell.as_str())?;
        let region = self.regions.get(shell.region.as_str())?;
        self.bodies.get(region.body.as_str()).copied()
    }
}

struct FaceStates<'a> {
    ir: &'a CadIr,
    eval_by_id: FastMap<&'a str, usize>,
    scope_by_id: FastMap<&'a str, usize>,
}

impl<'a> FaceStates<'a> {
    fn new(ir: &'a CadIr) -> Self {
        let mut eval_by_id = FastMap::with_capacity_and_hasher(
            ir.design.evaluations.len(),
            FastBuildHasher::default(),
        );
        for (index, eval) in ir.design.evaluations.iter().enumerate() {
            eval_by_id.entry(eval.id.as_str()).or_insert(index);
        }
        let mut scope_by_id =
            FastMap::with_capacity_and_hasher(ir.design.scopes.len(), FastBuildHasher::default());
        for (index, scope) in ir.design.scopes.iter().enumerate() {
            scope_by_id
                .entry(scope.definition.as_str())
                .or_insert(index);
        }
        Self {
            ir,
            eval_by_id,
            scope_by_id,
        }
    }

    fn resolve(&mut self, start_idx: usize, limit: u64) -> Option<FaceState<'a>> {
        let mut chain = Vec::new();
        let mut visiting = FastSet::with_hasher(FastBuildHasher::default());
        let mut cur = start_idx;
        let root = loop {
            if !visiting.insert(cur) {
                return None;
            }
            let eval = &self.ir.design.evaluations[cur];
            let content = eval.content.as_ref()?;
            chain.push(cur);
            if !u64::try_from(chain.len()).is_ok_and(|len| len <= limit) {
                return None;
            }
            match &content.base {
                StateBase::Empty => break None,
                StateBase::Current(at) => {
                    let &scope_idx = self.scope_by_id.get(eval.scope.as_str())?;
                    let current_idx = self.ir.design.scopes[scope_idx]
                        .current
                        .iter()
                        .position(|entry| &entry.at == at)?;
                    break Some((scope_idx, current_idx));
                }
                StateBase::Evaluation(base) => {
                    cur = *self.eval_by_id.get(base.as_str())?;
                }
            }
        };

        let mut bodies: FastMap<&'a str, &'a Body> =
            FastMap::with_hasher(FastBuildHasher::default());
        let mut regions: FastMap<&'a str, &'a Region> =
            FastMap::with_hasher(FastBuildHasher::default());
        let mut shells: FastMap<&'a str, &'a Shell> =
            FastMap::with_hasher(FastBuildHasher::default());
        let mut faces: FastMap<&'a str, &'a Face> =
            FastMap::with_hasher(FastBuildHasher::default());
        let mut face_order: Vec<&'a str> = Vec::new();
        let mut surfaces: FastMap<&'a str, &'a Surface> =
            FastMap::with_hasher(FastBuildHasher::default());

        if let Some((scope_idx, current_idx)) = root {
            let current = &self.ir.design.scopes[scope_idx].current[current_idx];
            if !current.bodies.is_empty() {
                let geom = &self.ir.geometry;
                let mut body_ids: FastSet<&'a str> = FastSet::with_capacity_and_hasher(
                    current.bodies.len(),
                    FastBuildHasher::default(),
                );
                for id in &current.bodies {
                    body_ids.insert(id.as_str());
                }
                for body in &geom.bodies {
                    if body_ids.contains(body.id.as_str()) {
                        bodies.insert(body.id.as_str(), body);
                    }
                }
                let mut shell_ids: FastSet<&'a str> =
                    FastSet::with_hasher(FastBuildHasher::default());
                for region in &geom.regions {
                    if bodies.contains_key(region.body.as_str()) {
                        regions.insert(region.id.as_str(), region);
                        for shell in region.stated_shells() {
                            shell_ids.insert(shell.as_str());
                        }
                    }
                }
                for shell in &geom.shells {
                    if regions.contains_key(shell.region.as_str())
                        || shell_ids.contains(shell.id.as_str())
                    {
                        shells.insert(shell.id.as_str(), shell);
                    }
                }
                let mut surface_ids: FastSet<&'a str> =
                    FastSet::with_hasher(FastBuildHasher::default());
                for face in &geom.faces {
                    if shells.contains_key(face.shell.as_str()) {
                        if faces.insert(face.id.as_str(), face).is_none() {
                            face_order.push(face.id.as_str());
                        }
                        surface_ids.insert(face.surface.as_str());
                    }
                }
                for surface in &geom.surfaces {
                    if surface_ids.contains(surface.id.as_str()) {
                        surfaces.insert(surface.id.as_str(), surface);
                    }
                }
            }
        }

        let mut face_dups: FastSet<&'a str> = FastSet::with_hasher(FastBuildHasher::default());
        let mut surface_dups: FastSet<&'a str> = FastSet::with_hasher(FastBuildHasher::default());
        if root.is_some() {
            let geom = &self.ir.geometry;
            let mut seen_faces: FastSet<&'a str> = FastSet::with_hasher(FastBuildHasher::default());
            for face in &geom.faces {
                if faces.contains_key(face.id.as_str()) && !seen_faces.insert(face.id.as_str()) {
                    face_dups.insert(face.id.as_str());
                }
            }
            let mut seen_surfaces: FastSet<&'a str> =
                FastSet::with_hasher(FastBuildHasher::default());
            for surface in &geom.surfaces {
                if surfaces.contains_key(surface.id.as_str())
                    && !seen_surfaces.insert(surface.id.as_str())
                {
                    surface_dups.insert(surface.id.as_str());
                }
            }
        }

        for eval_idx in chain.into_iter().rev() {
            let content = self.ir.design.evaluations[eval_idx].content.as_ref()?;
            for removed in &content.delta.removed {
                let id = record_ref_id(removed);
                bodies.remove(id);
                regions.remove(id);
                shells.remove(id);
                if faces.remove(id).is_some() {
                    face_dups.remove(id);
                }
                if surfaces.remove(id).is_some() {
                    surface_dups.remove(id);
                }
            }
            for body in &content.delta.records.bodies {
                bodies.insert(body.id.as_str(), body);
            }
            for region in &content.delta.records.regions {
                regions.insert(region.id.as_str(), region);
            }
            for shell in &content.delta.records.shells {
                shells.insert(shell.id.as_str(), shell);
            }
            for face in &content.delta.records.faces {
                let id = face.id.as_str();
                if faces.insert(id, face).is_none() {
                    face_order.push(id);
                }
            }
            for surface in &content.delta.records.surfaces {
                surfaces.insert(surface.id.as_str(), surface);
            }
        }

        let mut ordered_faces = Vec::with_capacity(faces.len());
        let mut face_unique =
            FastMap::with_capacity_and_hasher(faces.len(), FastBuildHasher::default());
        for id in face_order {
            if let Some(face) = faces.get(id).copied() {
                ordered_faces.push(face);
                let val = (!face_dups.contains(id)).then_some(face);
                face_unique.insert(id, val);
            }
        }
        let mut surface_unique =
            FastMap::with_capacity_and_hasher(surfaces.len(), FastBuildHasher::default());
        for (id, surface) in surfaces {
            let val = (!surface_dups.contains(id)).then_some(surface);
            surface_unique.insert(id, val);
        }

        Some(FaceState {
            bodies,
            regions,
            shells,
            faces: ordered_faces,
            face_unique,
            surfaces: surface_unique,
        })
    }
}

fn record_ref_id(reference: &cadmpeg_ir::design::refs::RecordRef) -> &str {
    use cadmpeg_ir::design::refs::RecordRef;
    match reference {
        RecordRef::Body(id) => id.as_str(),
        RecordRef::Region(id) => id.as_str(),
        RecordRef::Shell(id) => id.as_str(),
        RecordRef::Face(id) => id.as_str(),
        RecordRef::Loop(id) => id.as_str(),
        RecordRef::Coedge(id) => id.as_str(),
        RecordRef::Edge(id) => id.as_str(),
        RecordRef::Vertex(id) => id.as_str(),
        RecordRef::Point(id) => id.as_str(),
        RecordRef::Surface(id) => id.as_str(),
        RecordRef::Curve(id) => id.as_str(),
        RecordRef::Subd(id) => id.as_str(),
        RecordRef::Pcurve(id) => id.as_str(),
        RecordRef::ProceduralSurface(id) => id.as_str(),
        RecordRef::ProceduralCurve(id) => id.as_str(),
    }
}

#[cfg(test)]
fn retain_resolved_witness(pick: &mut Picked, state: &Topology, bodies: &[BodyId]) {
    let indexed = FaceState::from_topology(state);
    retain_resolved_witness_indexed(pick, &indexed, bodies);
}

fn retain_resolved_witness_indexed(pick: &mut Picked, state: &FaceState<'_>, bodies: &[BodyId]) {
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
            let face = (*state.face_unique.get(id.as_str())?)?;
            let body = state.owner_body(face)?;
            if !bodies.contains(&body.id)
                || body.transform.is_some_and(|transform| {
                    transform != cadmpeg_ir::transform::Transform::identity()
                })
            {
                return None;
            }
            let surface = (*state.surfaces.get(face.surface.as_str())?)?;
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

#[cfg(test)]
fn resolve_pick(
    pick: &mut Picked,
    state: Option<&Topology>,
    bodies: &[BodyId],
    tolerances: &Tolerances,
    feature: &FeatureId,
    losses: &mut Vec<LossNote>,
) -> bool {
    let indexed = state.map(FaceState::from_topology);
    resolve_pick_indexed(pick, indexed.as_ref(), bodies, tolerances, feature, losses)
}

fn resolve_pick_indexed(
    pick: &mut Picked,
    state: Option<&FaceState<'_>>,
    bodies: &[BodyId],
    tolerances: &Tolerances,
    feature: &FeatureId,
    losses: &mut Vec<LossNote>,
) -> bool {
    if pick.resolved.is_some() {
        if let Some(state) = state {
            retain_resolved_witness_indexed(pick, state, bodies);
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
    let body_filter: FastSet<&str> = bodies.iter().map(BodyId::as_str).collect();
    let mut considered = 0usize;
    let mut skipped = 0usize;
    let mut matching = 0usize;
    let mut matched = None;
    for face in &state.faces {
        let Some(body) = state
            .owner_body(face)
            .filter(|body| body_filter.contains(body.id.as_str()))
        else {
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
            .get(face.surface.as_str())
            .and_then(|slot| *slot)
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
