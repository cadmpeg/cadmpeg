// SPDX-License-Identifier: Apache-2.0
//! Reconcile planar Extrude termination recipes with their stored caps.

use crate::design::sketches::{Sketch, SketchFrame};
use std::collections::{BTreeSet, HashMap, HashSet};

use crate::design::face_resolve::FaceSelection;
use cadmpeg_core::decode::WorkBudget;
use cadmpeg_core::CodecError;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::report::loss::LossNote;

use super::extrude_face_offset::along_face;
use super::face_operand_history::OwnNameFace;
use super::face_recipe::{own_name::named_faces, FaceRecipeIndex, MAX_FACE_RECIPE_MATCH_WORK};
use super::output_chain::OutputChain;
use crate::design::decode::operands::limit_places::LimitPlaces;
use crate::design::extrude_travel::{TravelEnd, TravelSides, TravelStart};
use crate::design::extrusions::Extrusion;
use crate::design::profiles::ProfileRef;
use crate::history_records::{
    AsmDeltaState, AsmHistoricalPlane, AsmHistoricalTopology, AsmHistoricalTransition, AsmHistory,
};
use crate::records::feature::scope_layout::sole;
use crate::records::topology::{
    construction::DesignConstructionOperandGroup, face::DesignFaceOperand,
};

pub(crate) struct Inputs<'a> {
    pub(crate) groups: &'a [DesignConstructionOperandGroup],
    /// The two places of each group that selects in another occurrence.
    pub(crate) places: &'a HashMap<String, LimitPlaces>,
    pub(crate) operands: &'a mut [DesignFaceOperand],
    /// The faces that the recipes of operands name, not charged yet.
    pub(crate) own_names: &'a mut Vec<OwnNameFace>,
    pub(crate) histories: &'a [AsmHistory],
    pub(crate) scope_histories: &'a HashMap<String, String>,
    pub(crate) linear_tolerance: f64,
    pub(crate) angular_tolerance: f64,
}

pub(crate) mod across_travel;

/// The faces that the extrusions of some scopes end at, by scope.
pub(crate) type Targets = HashMap<String, Target>;

/// What the group that an extrusion ends at selects.
#[derive(Debug, PartialEq)]
pub(crate) struct Target {
    pub(crate) group: String,
    /// The state and the face of it, where the stored caps show one.
    pub(crate) face: Option<(i64, i64)>,
}

/// State the face that the operand of each extrusion to one face selects,
/// where its recipe and the stored caps show it, else no face. An extrusion
/// whose profile has its normal in `normals` keeps no face along its travel.
pub(crate) fn bind(
    extrusions: &[Extrusion<'_>],
    sketches: &[Sketch],
    normals: &across_travel::ProfileNormals,
    input: &mut Inputs<'_>,
) -> Result<(Targets, Vec<LossNote>), CodecError> {
    let mut targets = Targets::new();
    let mut losses = Vec::new();
    let mut recipe_cache =
        crate::history_records::fast_map::FastMap::<(usize, usize), FaceRecipeIndex>::default();
    for extrusion in extrusions {
        let mut charged = Vec::new();
        let mut target = reconciled(extrusion, sketches, input, &mut recipe_cache, &mut charged)?;
        if let Some(normal) = normals.get(&extrusion.scope.id) {
            let refused = across_travel::refuse(extrusion, *normal, input);
            if refused.target.is_some() {
                target = refused.target;
                charged.clear();
            }
            charged.extend(refused.losses);
        }
        losses.append(&mut charged);
        if let Some(target) = target {
            targets.insert(extrusion.scope.id.clone(), target);
        }
    }
    Ok((targets, losses))
}

/// The face that `extrusion` ends at, where a recipe of its operand names one.
fn reconciled(
    extrusion: &Extrusion<'_>,
    sketches: &[Sketch],
    input: &mut Inputs<'_>,
    recipe_cache: &mut crate::history_records::fast_map::FastMap<(usize, usize), FaceRecipeIndex>,
    losses: &mut Vec<LossNote>,
) -> Result<Option<Target>, CodecError> {
    let Extrusion {
        scope,
        travel,
        profile,
        ..
    } = extrusion;
    let TravelSides::One(TravelEnd::Faces {
        group: native,
        offset,
    }) = &travel.sides
    else {
        return Ok(None);
    };
    if other_component::is_elsewhere(native, input.places) {
        return Ok(None);
    }
    let Some(state) = super::face_selections::extrude_selection_state(
        scope,
        input.scope_histories,
        input.histories,
    ) else {
        return Ok(None);
    };
    let history = &input.histories[state.history];
    let current = &history.states()[state.state];
    let previous = &history.states()[state.previous];
    let Some(changed) = changed_faces(input.histories, history, current, previous) else {
        return Ok(None);
    };
    let Some((before, after)) = history.topology(previous).zip(history.topology(current)) else {
        return Ok(None);
    };
    let faces = |group: &str, operands: &[DesignFaceOperand]| {
        let Some(group) = sole(input.groups.iter().filter(|held| held.id == group)) else {
            return Ok(None);
        };
        let mut selection = crate::design::face_resolve::selected_limit(scope, group, operands)?;
        let updated = current
            .transition
            .as_ref()
            .map_or(&[][..], |transition| &transition.topology.faces.updated);
        super::selection::bind_face_selection(
            &mut selection,
            scope,
            input.groups,
            operands,
            updated,
        );
        Ok::<_, CodecError>(Some((group, selection)))
    };
    let Some((group, face)) = faces(native, input.operands)? else {
        return Ok(None);
    };
    let [member] = group.members() else {
        return Ok(None);
    };
    let start_face = match &travel.start {
        TravelStart::Faces { group, .. } => faces(group, input.operands)?
            .and_then(|(_, face)| selection_slots(&face))
            .and_then(|slots| sole(slots.into_iter())),
        _ => None,
    };
    let Some(operand) = sole(input.operands.iter_mut().filter(|operand| {
        operand.scope_record_index == group.scope_record_index
            && operand.group_record_index() == Some(group.record_index)
            && operand.record_index() == member.value
            && crate::ids::native_stream(&operand.id) == crate::ids::native_stream(&group.id)
    })) else {
        return Ok(None);
    };
    let referenced: BTreeSet<_> = operand
        .recipe_references
        .iter()
        .flat_map(super::face_resolution::effective_faces)
        .filter_map(|face| super::body_closures::stable_ref(face.as_str()))
        .collect();
    if referenced.is_empty() {
        return Ok(None);
    }
    let named = named_faces(operand, &before);
    let targets = if named.is_empty() {
        &referenced
    } else {
        &named
    };
    let retained = selection_slots(&face).unwrap_or_default();
    let stands = !retained.is_empty() && retained.iter().all(|slot| targets.contains(slot));
    if stands && named.is_empty() {
        return Ok(None);
    }
    let kept = !retained.is_empty() && retained.iter().all(|slot| referenced.contains(slot));
    let sole_retained = match retained[..] {
        [slot] if stands => Some(slot),
        _ => None,
    };
    let recipe_key = (state.history, state.previous);
    let has_multi_named = named.len() > 1;
    if has_multi_named {
        let recipes = recipe_cache
            .entry(recipe_key)
            .or_insert_with(|| FaceRecipeIndex::new(&before));
        if let Some(slot) = sole_retained {
            if recipes.binds_face(operand, slot) {
                return Ok(None);
            }
        }
    }
    let admitted = |slot: &i64| named.is_empty() || named.contains(slot);
    let derived: BTreeSet<_> = retained.into_iter().collect();
    let retained: BTreeSet<_> = derived.iter().copied().filter(admitted).collect();
    let preceding = &operand.preceding_candidate_faces;
    let candidate = match preceding.as_slice() {
        [face] => Some(face),
        _ => match operand.changed_candidate_faces.as_slice() {
            [face] if preceding.contains(face) => Some(face),
            _ => None,
        },
    };
    let had_candidate = !matches!(face, FaceSelection::Native(_)) || candidate.is_some();
    let prior: BTreeSet<_> = candidate
        .and_then(|face| super::body_closures::stable_ref(face.as_str()))
        .into_iter()
        .collect();
    let preceding: BTreeSet<_> = prior.iter().copied().filter(admitted).collect();
    let tolerances = (input.linear_tolerance, input.angular_tolerance);
    let sketch = profile_frame(profile, sketches);
    let (selected, contradicting, capped_candidate) = sketch
        .and_then(|SketchFrame { origin, normal, .. }| {
            let sweep = normal.get().scale(travel.sign()?).unit()?;
            let start = match &travel.start {
                TravelStart::ProfilePlane => Some(origin.get()),
                TravelStart::Offset(offset) => Some(origin.get().translated(normal.get(), *offset)),
                TravelStart::Faces { offset, .. } => start_face.and_then(|slot| {
                    let offset = along_face(&before, slot, *offset, sweep, input.angular_tolerance);
                    Some(exact_plane(&before, slot)?.origin.translated(sweep, offset))
                }),
                TravelStart::Unread => None,
            };
            let caps: Vec<_> = changed
                .iter()
                .filter_map(|slot| exact_plane(&after, *slot))
                .collect();
            let terminal_caps: Vec<_> = caps
                .iter()
                .copied()
                .filter(|cap| {
                    start.is_some_and(|start| crosses_travel(cap, start, sweep, tolerances))
                })
                .collect();
            let retained_caps = if terminal_caps.is_empty() {
                caps.as_slice()
            } else {
                terminal_caps.as_slice()
            };
            let cap_match = |candidates, start, caps: &[&AsmHistoricalPlane]| {
                select_target(
                    candidates,
                    &before,
                    caps,
                    start,
                    sweep,
                    (*offset)?,
                    tolerances,
                )
            };
            let ahead =
                |candidates| start.and_then(|start| cap_match(candidates, Some(start), &caps));
            let mut selected = ahead(targets);
            // A cap in the plane of several faces of one name selects none of them.
            if named.len() < 2 {
                selected = selected
                    .or_else(|| cap_match(&retained, None, retained_caps))
                    .or_else(|| cap_match(&preceding, None, retained_caps));
            }
            let contradicting = match selected {
                None => ahead(&referenced),
                Some(_) => None,
            };
            let capped_candidate = contradicting
                .or_else(|| cap_match(&derived, None, retained_caps))
                .or_else(|| cap_match(&prior, None, retained_caps));
            Some((selected, contradicting, capped_candidate))
        })
        .unwrap_or_default();
    let assumed = |selection: &str| {
        let caps = contradicting.map_or_else(
            || "no stored cap confirms it alone".to_owned(),
            |other| format!("a stored cap agrees with face {other}, which does not carry the name"),
        );
        crate::loss::F3dLossCode::FeatureFaceRecipeOwnNameAssumed.note(format!(
            "Extrude termination {} selects {selection} by the names of the first prefix operand of its recipe; no complete face boundary confirms the selection, and {caps}.", operand.id
        ))
    };
    let own = if has_multi_named {
        recipe_cache.get(&recipe_key).and_then(|recipes| {
            let work = WorkBudget::new(MAX_FACE_RECIPE_MATCH_WORK);
            recipes.resolve_own_name(operand, &before, &work).ok()?
        })
    } else {
        None
    };
    if let Some(slot) = sole_retained {
        if selected == Some(slot) {
            OwnNameFace::settle(input.own_names, &operand.id);
            return Ok(None);
        }
        if selected.is_none() && (named.len() == 1 || own == Some(slot)) {
            if contradicting.is_some()
                && (has_multi_named
                    || !recipe_cache
                        .entry(recipe_key)
                        .or_insert_with(|| FaceRecipeIndex::new(&before))
                        .binds_face(operand, slot))
            {
                OwnNameFace::settle(input.own_names, &operand.id);
                losses.push(assumed(&format!("preceding face {slot}")));
            }
            return Ok(None);
        }
        if let Some(capped) = selected.filter(|_| own == Some(slot)) {
            losses.push(crate::loss::F3dLossCode::FeatureFaceRecipeOwnNameAssumed.note(format!(
                "Extrude termination {} selects preceding face {capped} in place of face {slot}, which carries the same names of the first prefix operand of its recipe: a stored cap agrees with face {capped}.", operand.id
            )));
        }
    }
    OwnNameFace::settle(input.own_names, &operand.id);
    let selected = selected.or_else(|| {
        let slot = if has_multi_named {
            let recipes = recipe_cache.get(&recipe_key)?;
            own.or_else(|| {
                let work = WorkBudget::new(MAX_FACE_RECIPE_MATCH_WORK);
                let closest = recipes.closest_named_faces(operand, &named, &work).ok()?;
                equal_target(&closest, &retained, &before, tolerances)
            })?
        } else {
            named.first().copied()?
        };
        losses.push(assumed(&format!("preceding face {slot}")));
        Some(slot)
    });
    if selected.is_none() && stands {
        losses.push(assumed(&format!("preceding faces {retained:?}")));
        return Ok(None);
    }
    let undecided = |selection: &str| {
        crate::loss::F3dLossCode::FeatureExtrudeTargetCandidateAssumed.note(format!(
            "Extrude termination {} selects {selection} by the candidate rules: the first prefix operand of its recipe names faces {named:?}, and no recipe node, common plane or stored cap selects one of them.", operand.id
        ))
    };
    if selected.is_none() && kept {
        losses.push(undecided(&format!("preceding faces {derived:?}")));
        return Ok(None);
    }
    let selected = selected.or_else(|| {
        let slot = capped_candidate?;
        losses.push(undecided(&format!(
            "preceding face {slot}, with which a stored cap agrees,"
        )));
        Some(slot)
    });
    if let Some(slot) = selected {
        operand.resolved_face_slots = vec![slot];
        operand.resolved_active_face = None;
        return Ok(Some(Target {
            group: native.clone(),
            face: Some((state.previous_state_id, slot)),
        }));
    }
    operand.resolved_face_slots.clear();
    operand.resolved_active_face = None;
    if had_candidate {
        losses.push(crate::loss::F3dLossCode::FeatureExtrudeTargetDisputed.note(format!(
            "Extrude termination {} retains its native recipe because its derived faces and recipe candidates have no unique stored-cap agreement.", operand.id
        )));
    }
    Ok(Some(Target {
        group: native.clone(),
        face: None,
    }))
}

/// The target among the faces `closest`, which the recipe names equally well:
/// the sole face, else the one that `retained` holds alone, else the first of
/// faces in one plane.
fn equal_target(
    closest: &[i64],
    retained: &BTreeSet<i64>,
    before: &AsmHistoricalTopology,
    tolerances: (f64, f64),
) -> Option<i64> {
    let (&first, others) = closest.split_first()?;
    if others.is_empty() {
        return Some(first);
    }
    if let Some(slot) = sole(retained.iter()).filter(|slot| closest.contains(slot)) {
        return Some(*slot);
    }
    share_plane(closest, before, tolerances).then_some(first)
}

/// Whether `faces` lie on one plane of `topology`.
pub(super) fn share_plane(
    faces: &[i64],
    topology: &AsmHistoricalTopology,
    (linear, angular): (f64, f64),
) -> bool {
    let mut planes = faces.iter().map(|slot| exact_plane(topology, *slot));
    let Some(Some(plane)) = planes.next() else {
        return false;
    };
    planes.all(|other| {
        other.is_some_and(|other| {
            let offset = other.origin.vector_from(plane.origin).dot(plane.normal);
            (other.normal.dot(plane.normal).abs() - 1.0).abs() <= angular && offset.abs() <= linear
        })
    })
}

/// The frame of the sketch that `profile` lies in.
fn profile_frame(profile: &ProfileRef, sketches: &[Sketch]) -> Option<SketchFrame> {
    let id = profile.planar()?.sketch()?;
    let sketch = sketches.iter().find(|sketch| sketch.id == *id)?;
    Some(sketch.frame)
}

/// Whether `cap` lies across the unit direction `sweep` and away from the
/// plane through `start`.
fn crosses_travel(
    cap: &AsmHistoricalPlane,
    start: Point3,
    sweep: Vector3,
    (linear, angular): (f64, f64),
) -> bool {
    (cap.normal.dot(sweep).abs() - 1.0).abs() <= angular
        && cap.origin.vector_from(start).dot(sweep).abs() > linear
}

/// The transitions from the preceding state to the result state, in order: the
/// result transition alone when it follows the preceding state, otherwise every
/// transition of the complete chain.
pub(super) fn transitions_between<'a>(
    histories: &[AsmHistory],
    history: &'a AsmHistory,
    current: &'a AsmDeltaState,
    previous: &AsmDeltaState,
) -> Option<Vec<&'a AsmHistoricalTransition>> {
    let transition = current.transition.as_ref()?;
    if transition.previous_state_id == Some(previous.state_id) {
        Some(vec![transition])
    } else {
        let chain = OutputChain::resolve(
            histories,
            current.state_id,
            previous.state_id,
            Some(&history.id),
        )?;
        let states = crate::history_records::states::history_state_index(history);
        chain
            .states
            .iter()
            .rev()
            .map(|id| states.get(id).copied().flatten()?.transition.as_ref())
            .collect()
    }
}

/// The faces inserted or updated from the preceding state to the result
/// state, in transition order.
pub(super) fn changed_faces(
    histories: &[AsmHistory],
    history: &AsmHistory,
    current: &AsmDeltaState,
    previous: &AsmDeltaState,
) -> Option<Vec<i64>> {
    let transitions = transitions_between(histories, history, current, previous)?;
    let mut changed = Vec::new();
    let mut seen = HashSet::new();
    for transition in transitions {
        let faces = &transition.topology.faces;
        for slot in faces.inserted.iter().chain(&faces.updated) {
            if seen.insert(*slot) {
                changed.push(*slot);
            }
        }
    }
    Some(changed)
}

fn selection_slots(face: &FaceSelection) -> Option<Vec<i64>> {
    match face {
        FaceSelection::Resolved { faces, .. } => faces
            .iter()
            .map(|face| super::body_closures::stable_ref(face.as_str()))
            .collect(),
        FaceSelection::Historical { faces, .. } => faces
            .iter()
            .map(|face| face.as_str().rsplit_once(':')?.1.parse().ok())
            .collect(),
        _ => None,
    }
}

pub(super) fn exact_plane(
    topology: &AsmHistoricalTopology,
    slot: i64,
) -> Option<&AsmHistoricalPlane> {
    if !topology.faces.contains(&slot) {
        return None;
    }
    super::selection::unique_face_plane(topology, slot)
}

fn select_target(
    referenced: &BTreeSet<i64>,
    before: &AsmHistoricalTopology,
    caps: &[&AsmHistoricalPlane],
    start: Option<Point3>,
    sweep: Vector3,
    offset: f64,
    tolerances: (f64, f64),
) -> Option<i64> {
    let (linear, angular) = tolerances;
    let length = sweep.norm();
    if !length.is_finite() || length <= 0.0 {
        return None;
    }
    let sweep = sweep.scale(length.recip());
    let aligned = |normal: Vector3| (normal.dot(sweep).abs() - 1.0).abs() <= angular;
    let mut matching = referenced.iter().copied().filter(|slot| {
        let Some(target) = exact_plane(before, *slot) else {
            return false;
        };
        if !aligned(target.normal) {
            return false;
        }
        let offset = along_face(before, *slot, offset, sweep, angular);
        let end = target.origin.translated(sweep, offset);
        start.is_none_or(|start| end.vector_from(start).dot(sweep) > linear)
            && caps.iter().any(|cap| {
                aligned(cap.normal) && cap.origin.vector_from(end).dot(sweep).abs() <= linear
            })
    });
    let selected = matching.next()?;
    matching.next().is_none().then_some(selected)
}

pub(crate) mod other_component;
#[cfg(test)]
mod tests;
