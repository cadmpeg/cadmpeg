// SPDX-License-Identifier: Apache-2.0
//! Face witnesses in the input state after stored base geometry.

use cadmpeg_core::decode::{insert_unique, DecodeContext, ResourceLimits};
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::evaluation::CurrentState;
use cadmpeg_ir::design::feature::{FeatureOperation, StoredOrigin};
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::refs::{EntityRef, Evaluated, Member, Position};
use cadmpeg_ir::design::selection::{Anchor, Members, PickTarget, Picked, Picks};
use cadmpeg_ir::document::Topology;
use cadmpeg_ir::geometry::{parallel, InlineSurface, SolvedSurfaceGeometry, Surface};
use cadmpeg_ir::ids::BodyId;
use cadmpeg_ir::math::portable::Portable;
use cadmpeg_ir::queries::state_view::StateChains;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::topology::{Body, Face, Region, Shell};
use cadmpeg_ir::units::Tolerances;
use cadmpeg_ir::CadIr;

use crate::loss::F3dLossCode;
use cadmpeg_f3d_native::history_records::fast_map::{FastMap, FastSet};
use cadmpeg_ir::identity_hash::FastBuildHasher;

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
                    origin: StoredOrigin::Base {} | StoredOrigin::Linked(_),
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
                .and_then(|r| r.resolve(idx, &ctx.policy().limits))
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

struct StateTables<'a, 'b> {
    bodies: FastMap<&'a str, &'a Body>,
    regions: &'b FastMap<&'a str, &'a Region>,
    shells: &'b FastMap<&'a str, &'a Shell>,
    faces: &'b FastMap<&'a str, &'a Face>,
    face_order: Vec<&'a str>,
    surfaces: FastMap<&'a str, &'a Surface>,
    stored_faces: &'b FastMap<&'a str, Option<()>>,
    stored_surfaces: &'b FastMap<&'a str, Option<()>>,
}

struct FaceState<'a> {
    bodies: FastMap<&'a str, &'a Body>,
    owners: cadmpeg_ir::topology::owners::BodyOwners<'a>,
    faces: Vec<&'a Face>,
    face_unique: FastMap<&'a str, Option<&'a Face>>,
    surfaces: FastMap<&'a str, Option<&'a Surface>>,
}

impl<'a> FaceState<'a> {
    #[cfg(test)]
    fn from_topology(topology: &'a Topology) -> Self {
        let bodies = topology
            .bodies
            .iter()
            .map(|body| (body.id.as_str(), body))
            .collect();
        let regions = topology
            .regions
            .iter()
            .map(|region| (region.id.as_str(), region))
            .collect();
        let shells = topology
            .shells
            .iter()
            .map(|shell| (shell.id.as_str(), shell))
            .collect();
        let mut faces = FastMap::with_hasher(FastBuildHasher::default());
        let mut face_order = Vec::with_capacity(topology.faces.len());
        let mut stored_faces = FastMap::default();
        for face in &topology.faces {
            if faces.insert(face.id.as_str(), face).is_none() {
                face_order.push(face.id.as_str());
            }
            insert_unique(&mut stored_faces, face.id.as_str(), ());
        }
        let mut surfaces = FastMap::with_hasher(FastBuildHasher::default());
        let mut stored_surfaces = FastMap::default();
        for surface in &topology.surfaces {
            surfaces.insert(surface.id.as_str(), surface);
            insert_unique(&mut stored_surfaces, surface.id.as_str(), ());
        }
        let tables = StateTables {
            bodies,
            regions: &regions,
            shells: &shells,
            faces: &faces,
            face_order,
            surfaces,
            stored_faces: &stored_faces,
            stored_surfaces: &stored_surfaces,
        };
        Self::build(tables)
    }

    fn build(tables: StateTables<'a, '_>) -> Self {
        let StateTables {
            bodies,
            regions,
            shells,
            faces,
            face_order,
            surfaces,
            stored_faces,
            stored_surfaces,
        } = tables;
        let mut ordered_faces = Vec::with_capacity(faces.len());
        let mut face_unique =
            FastMap::with_capacity_and_hasher(faces.len(), FastBuildHasher::default());
        for id in face_order {
            if let Some(face) = faces.get(id).copied() {
                let val = (stored_faces.get(id) != Some(&None)).then_some(face);
                if face_unique.insert(id, val).is_none() {
                    ordered_faces.push(face);
                }
            }
        }
        let mut surface_unique =
            FastMap::with_capacity_and_hasher(surfaces.len(), FastBuildHasher::default());
        for (id, surface) in surfaces {
            let val = (stored_surfaces.get(id) != Some(&None)).then_some(surface);
            surface_unique.insert(id, val);
        }
        let owners = cadmpeg_ir::topology::owners::BodyOwners::from_refs(
            regions.values().copied(),
            shells.values().copied(),
        );
        Self {
            bodies,
            owners,
            faces: ordered_faces,
            face_unique,
            surfaces: surface_unique,
        }
    }

    fn owner_body(&self, face: &Face) -> Option<&'a Body> {
        let body_id = self.owners.of_face(face)?;
        self.bodies.get(body_id.as_str()).copied()
    }
}

struct FaceStates<'a> {
    geometry: &'a Topology,
    chains: StateChains<'a, &'a CurrentState>,
}

impl<'a> FaceStates<'a> {
    fn new(ir: &'a CadIr) -> Self {
        Self {
            geometry: &ir.geometry,
            chains: ir.state_chains(),
        }
    }

    fn resolve(&mut self, index: usize, limits: &ResourceLimits) -> Option<FaceState<'a>> {
        let chain = self.chains.chain(index, limits).ok()?;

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

        if let Some(current) = chain.root {
            if !current.bodies.is_empty() {
                let geom = self.geometry;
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

        let mut stored_faces = FastMap::<&str, Option<()>>::default();
        let mut stored_surfaces = FastMap::<&str, Option<()>>::default();
        if chain.root.is_some() {
            for face in &self.geometry.faces {
                if faces.contains_key(face.id.as_str()) {
                    insert_unique(&mut stored_faces, face.id.as_str(), ());
                }
            }
            for surface in &self.geometry.surfaces {
                if surfaces.contains_key(surface.id.as_str()) {
                    insert_unique(&mut stored_surfaces, surface.id.as_str(), ());
                }
            }
        }

        for delta in chain.deltas() {
            for removed in &delta.removed {
                let id = removed.id();
                bodies.remove(id);
                regions.remove(id);
                shells.remove(id);
                if faces.remove(id).is_some() {
                    stored_faces.remove(id);
                }
                if surfaces.remove(id).is_some() {
                    stored_surfaces.remove(id);
                }
            }
            for body in &delta.records.bodies {
                bodies.insert(body.id.as_str(), body);
            }
            for region in &delta.records.regions {
                regions.insert(region.id.as_str(), region);
            }
            for shell in &delta.records.shells {
                shells.insert(shell.id.as_str(), shell);
            }
            for face in &delta.records.faces {
                let id = face.id.as_str();
                if faces.insert(id, face).is_none() {
                    face_order.push(id);
                }
            }
            for surface in &delta.records.surfaces {
                surfaces.insert(surface.id.as_str(), surface);
            }
        }

        Some(FaceState::build(StateTables {
            bodies,
            regions: &regions,
            shells: &shells,
            faces: &faces,
            face_order,
            surfaces,
            stored_faces: &stored_faces,
            stored_surfaces: &stored_surfaces,
        }))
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
            let solved = surface.geometry.solved()?;
            let flat = solved.flattened();
            InlineSurface::from_solved(flat.as_deref().unwrap_or(solved))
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
            .and_then(|surface| surface.geometry.solved()?.flattened())
            .is_some_and(|surface| same_surface(witness, surface.as_ref(), tolerances));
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
    let angular = tolerances.angular.get().portable_sin();
    match (witness, surface) {
        (InlineSurface::Cylinder(left), SolvedSurfaceGeometry::Cylinder(right)) => {
            (left.radius().get() - right.radius().get()).abs() <= linear
                && parallel::lines(
                    (left.origin().get(), *left.frame().axis()),
                    (right.origin().get(), *right.frame().axis()),
                    angular,
                )
                .is_some_and(|(_, distance)| distance <= linear)
        }
        (InlineSurface::Plane(left), SolvedSurfaceGeometry::Plane(right)) => parallel::planes(
            (left.origin().get(), *left.frame().axis()),
            (right.origin().get(), *right.frame().axis()),
            angular,
        )
        .is_some_and(|(_, distance)| distance.abs() <= linear),
        _ => false,
    }
}

#[cfg(test)]
mod tests;
