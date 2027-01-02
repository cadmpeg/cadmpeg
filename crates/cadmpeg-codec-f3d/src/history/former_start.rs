// SPDX-License-Identifier: Apache-2.0
//! Start an Extrude at the face that its start recipe names in an earlier state,
//! where an earlier step deletes that face and the stored caps show its plane
//! ([spec §3.1](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/f3d.md#31-design-metadata)).

use crate::design::scope_histories::ScopeHistories;
use std::collections::{BTreeSet, HashMap};

use cadmpeg_f3d_native::history_records::fast_map::FastSet;

use cadmpeg_core::CodecError;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::report::loss::LossNote;

use super::body_closures::stable_ref;
use super::extrude_target::{
    aligned, changed_faces, profile_frame, sole_face_member_by_id, Target, Targets,
};
use super::face_boundaries::{face_turnover_across_state_chain, FaceTurnover};
use super::face_operand_history::bind_historical_recipe_reference_candidates;
use super::face_recipe::own_name::read_named_faces;
use super::face_selections::scope_selection_state;
use super::recipe_index::RecipeTopologyCache;
use super::topology_rows::FacePlanes;
use crate::design::decode::operands::limit_places::LimitPlaces;
use crate::design::extrude_travel::{TravelEnd, TravelSides, TravelStart};
use crate::design::extrusions::Extrusion;
use crate::design::sketches::Sketch;
use crate::loss::F3dLossCode;
use cadmpeg_f3d_native::history_records::{AsmHistoricalPlane, AsmHistoricalTopology, AsmHistory};
use cadmpeg_f3d_native::records::feature::scope_layout::sole;
use cadmpeg_f3d_native::records::topology::{
    construction::DesignConstructionOperandGroup, face::DesignFaceOperand,
};

pub(crate) struct Inputs<'a> {
    pub(crate) groups: &'a [DesignConstructionOperandGroup],
    pub(crate) places: &'a HashMap<String, LimitPlaces>,
    pub(crate) operands: &'a mut [DesignFaceOperand],
    pub(crate) histories: &'a [AsmHistory],
    pub(crate) scope_histories: &'a ScopeHistories,
    pub(crate) linear_tolerance: f64,
    pub(crate) angular_tolerance: f64,
}

/// The stored travel of an Extrude and the plane faces that it leaves across it.
struct Travel {
    sweep: Vector3,
    length: f64,
    offset: f64,
    /// A point of each changed plane.
    caps: Vec<Point3>,
    /// A point of each inserted plane that takes the place of no deleted face.
    new_caps: Vec<Point3>,
    linear_tolerance: f64,
    angular_tolerance: f64,
}

impl Travel {
    fn is_across(&self, plane: &AsmHistoricalPlane) -> bool {
        aligned(plane.normal, self.sweep, self.angular_tolerance)
    }

    /// A point of the start plane at `face`, where the travel crosses its plane.
    fn start(
        &self,
        topology: &AsmHistoricalTopology,
        planes: &FacePlanes<'_>,
        face: i64,
    ) -> Option<Point3> {
        let plane = planes.plane(face).filter(|plane| self.is_across(plane))?;
        let outward = topology.outward_normal(face)?.unit()?;
        Some(plane.origin.translated(outward, self.offset))
    }

    fn height(&self, start: Point3, cap: Point3) -> f64 {
        cap.vector_from(start).dot(self.sweep)
    }

    fn ends_at_cap(&self, start: Point3) -> bool {
        self.caps
            .iter()
            .any(|cap| (self.height(start, *cap) - self.length).abs() <= self.linear_tolerance)
    }

    /// Whether a cap lies at the length from `start` on either side of it.
    fn reaches_cap(&self, start: Point3) -> bool {
        self.caps.iter().any(|cap| {
            (self.height(start, *cap).abs() - self.length).abs() <= self.linear_tolerance
        })
    }

    /// Whether a new cap lies farther from `start` than the travel goes.
    fn misses_cap(&self, start: Point3) -> bool {
        self.new_caps
            .iter()
            .any(|cap| self.height(start, *cap).abs() > self.length + self.linear_tolerance)
    }

    fn read_caps(
        &mut self,
        before_planes: &FacePlanes<'_>,
        after_planes: &FacePlanes<'_>,
        changed: &[i64],
        turnover: &FaceTurnover,
    ) {
        let across = |planes: &FacePlanes<'_>, face: &i64| {
            planes
                .plane(*face)
                .filter(|plane| self.is_across(plane))
                .map(|plane| plane.origin)
        };
        let caps: Vec<_> = changed
            .iter()
            .filter_map(|face| Some((*face, across(after_planes, face)?)))
            .collect();
        let deleted: Vec<_> = turnover
            .deleted
            .iter()
            .filter_map(|face| across(before_planes, face))
            .collect();
        self.new_caps = caps
            .iter()
            .filter(|(face, cap)| {
                turnover.inserted.contains(face)
                    && deleted
                        .iter()
                        .all(|old| self.height(*old, *cap).abs() > self.linear_tolerance)
            })
            .map(|(_, cap)| *cap)
            .collect();
        self.caps = caps.into_iter().map(|(_, cap)| cap).collect();
    }
}

/// Take the former own face of each start recipe whose own face the entered
/// state does not hold, and withdraw a start face that the new caps contradict.
pub(crate) fn bind(
    extrusions: &[Extrusion<'_>],
    sketches: &[Sketch],
    input: &mut Inputs<'_>,
    targets: &mut Targets,
) -> Result<Vec<LossNote>, CodecError> {
    let mut losses = Vec::new();
    for extrusion in extrusions {
        if let Some((target, loss)) = bind_start(extrusion, sketches, input)? {
            targets.insert(extrusion.scope.id.clone(), target);
            losses.push(loss);
        }
    }
    Ok(losses)
}

fn bind_start(
    extrusion: &Extrusion<'_>,
    sketches: &[Sketch],
    input: &mut Inputs<'_>,
) -> Result<Option<(Target, LossNote)>, CodecError> {
    let TravelStart::Faces { group: id, .. } = &extrusion.travel.start else {
        return Ok(None);
    };
    if input.places.contains_key(id) {
        return Ok(None);
    }
    let Some(mut travel) = travel(extrusion, sketches, input) else {
        return Ok(None);
    };
    let Some(operand) = sole_face_member_by_id(id, input.groups, input.operands) else {
        return Ok(None);
    };
    let held = match operand.resolved_face_slots[..] {
        [slot] => Some(slot),
        [] => operand
            .resolved_active_face
            .as_ref()
            .and_then(|face| stable_ref(face.as_str())),
        _ => return Ok(None),
    };
    let Some(state) = scope_selection_state(
        extrusion.scope,
        input.scope_histories.of(&extrusion.scope.id),
        input.histories,
        |_, _| true,
    ) else {
        return Ok(None);
    };
    let history = &input.histories[state.history];
    let current = &history.states()[state.state];
    let previous = &history.states()[state.previous];
    let Some((before, after)) = history.topology(previous).zip(history.topology(current)) else {
        return Ok(None);
    };
    let Some((changed, turnover)) = changed_faces(history, current, previous).zip(
        face_turnover_across_state_chain(history, current, previous.state_id),
    ) else {
        return Ok(None);
    };
    let before_planes = FacePlanes::new(&before);
    let after_planes = FacePlanes::new(&after);
    travel.read_caps(&before_planes, &after_planes, &changed, &turnover);
    let start = held.and_then(|face| travel.start(&before, &before_planes, face));
    if held.is_some() && start.is_none_or(|start| travel.reaches_cap(start)) {
        return Ok(None);
    }
    let mut recipe = operand.clone();
    let named = names_in(&mut recipe, &before)?;
    if named.as_ref().is_some_and(|faces| !faces.is_empty()) {
        return Ok(None);
    }
    if named.is_some() {
        if let Some((state_id, face)) = former_face(&mut recipe, history, state.previous, &travel)?
        {
            operand.resolved_face_slots = vec![face];
            operand.resolved_active_face = None;
            let loss = F3dLossCode::FeatureFaceRecipeOwnNameAssumed.note(format!(
                "Extrude start {} selects face {face} of state {state_id} by the names of the first prefix operand of its recipe: a later step deletes this face, no preceding face carries the names, and a plane of the Extrude lies at the stored distance from there (DR-335).",
                operand.id
            )).about(&operand.id);
            let target = Target {
                group: id.clone(),
                face: Some((state_id, face)),
            };
            return Ok(Some((target, loss)));
        }
    }
    let Some((held, _)) = held
        .zip(start)
        .filter(|(_, start)| travel.misses_cap(*start))
    else {
        return Ok(None);
    };
    operand.resolved_face_slots.clear();
    operand.resolved_active_face = None;
    let reason = if named.is_some() {
        "no preceding face carries the names of the first prefix operand of its recipe, and "
    } else {
        ""
    };
    let loss = F3dLossCode::FeatureFaceOperandFallbackContradicted.note(format!(
        "Extrude start {} withdraws preceding face {held}: {reason}a new plane of the Extrude lies outside the travel from face {held}.",
        operand.id
    )).about(&operand.id);
    let target = Target {
        group: id.clone(),
        face: None,
    };
    Ok(Some((target, loss)))
}

fn travel(extrusion: &Extrusion<'_>, sketches: &[Sketch], input: &Inputs<'_>) -> Option<Travel> {
    let TravelStart::Faces { offset, .. } = extrusion.travel.start else {
        return None;
    };
    let TravelSides::One(TravelEnd::Distance { length, .. }) = extrusion.travel.sides else {
        return None;
    };
    let frame = profile_frame(&extrusion.profile, sketches)?;
    let (sweep, _) = extrusion.travel.sweep(&frame)?;
    Some(Travel {
        sweep,
        length,
        offset,
        caps: Vec::new(),
        new_caps: Vec::new(),
        linear_tolerance: input.linear_tolerance,
        angular_tolerance: input.angular_tolerance,
    })
}

/// The faces of `topology` that the first prefix operand of `recipe` names,
/// or `None` when that operand cannot be read.
fn names_in(
    recipe: &mut DesignFaceOperand,
    topology: &AsmHistoricalTopology,
) -> Result<Option<BTreeSet<i64>>, CodecError> {
    let mut topologies = RecipeTopologyCache::default();
    for reference in &mut recipe.recipe_references {
        bind_historical_recipe_reference_candidates(reference, topology, &mut topologies)?;
    }
    Ok(read_named_faces(recipe, topology))
}

/// The state and the slot of the face that the last step before `entered`
/// deletes of the faces that the first prefix operand of `recipe` names. Of
/// several such faces it is the one from which `travel` ends at a cap.
fn former_face(
    recipe: &mut DesignFaceOperand,
    history: &AsmHistory,
    entered: usize,
    travel: &Travel,
) -> Result<Option<(i64, i64)>, CodecError> {
    let states = history.states();
    let chain = history.validated_state_chain().unwrap_or_default();
    let steps = chain.windows(2).skip_while(|step| step[0] != entered);
    for step in steps {
        let [newer, older] = [&states[step[0]], &states[step[1]]];
        let Some(transition) = &newer.transition else {
            break;
        };
        let deleted: FastSet<i64> = transition.topology.faces.deleted.iter().copied().collect();
        if deleted.is_empty() {
            continue;
        }
        let Some(topology) = history.topology(older) else {
            break;
        };
        let Some(mut named) = names_in(recipe, &topology)? else {
            break;
        };
        named.retain(|face| deleted.contains(face));
        if !named.is_empty() {
            let planes = FacePlanes::new(&topology);
            let face = sole(named.into_iter().filter(|face| {
                travel
                    .start(&topology, &planes, *face)
                    .is_some_and(|start| travel.ends_at_cap(start))
            }));
            return Ok(face.map(|face| (older.state_id, face)));
        }
    }
    Ok(None)
}

#[cfg(test)]
mod tests;
