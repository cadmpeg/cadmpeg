// SPDX-License-Identifier: Apache-2.0
//! Bind the Extrude terminations that select a face of another component, or of
//! another occurrence of the same component.

use crate::design::scope_histories::ScopeHistories;
use std::collections::{BTreeSet, HashMap};

use cadmpeg_core::decode::{BudgetExhausted, WorkBudget};
use cadmpeg_core::CodecError;
use cadmpeg_ir::geometry::InlineSurface;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::transform::Transform;

use super::{changed_faces, crosses_travel, equal_target, exact_plane, profile_frame, sole};
use crate::design::decode::operands::limit_places::{ConfirmedEnd, LimitPlaces};
use crate::design::extrude_travel::{TravelEnd, TravelSides, TravelStart};
use crate::design::extrusions::Extrusion;
use crate::design::face_resolve::effective_faces;
use crate::design::feature_project::scope_order::ScopeOrder;
use crate::design::sketches::Sketch;
use crate::history::body_closures::stable_ref;
use crate::history::brep_source::historical_brep_source;
use crate::history::combine_tools::component_of_context;
use crate::history::face_operand_history::bind_historical_recipe_reference_candidates;
use crate::history::face_recipe::own_name::{faces_with_full_name, named_faces};
use crate::history::face_recipe::{FaceRecipeIndex, MAX_FACE_RECIPE_MATCH_WORK};
use crate::history::face_selections::extrude_selection_state;
use crate::history::recipe_index::RecipeTopologyCache;
use crate::history::topology_rows;
use cadmpeg_f3d_native::history_records::states::unique_history_state;
use cadmpeg_f3d_native::history_records::{
    AsmDeltaState, AsmHistoricalPlane, AsmHistoricalTopology, AsmHistory,
};
use cadmpeg_f3d_native::ids::{document_prefix, native_stream};
use cadmpeg_f3d_native::records::feature::component_item::can_change_bodies;
use cadmpeg_f3d_native::records::feature::derived_base::OrderRecords;
use cadmpeg_f3d_native::records::feature::extrude::limit_face::DesignExtrudeLimitFace;
use cadmpeg_f3d_native::records::feature::scope::DesignParameterScope;
use cadmpeg_f3d_native::records::recipes::DesignComponentNamingSpace;
use cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandGroup;
use cadmpeg_f3d_native::records::topology::extrude_selection::DesignExtrudeFaceRole;
use cadmpeg_f3d_native::records::topology::face::DesignFaceOperand;

pub(crate) mod profile;
mod spline_end;
pub(crate) mod vertex;

pub(crate) struct Inputs<'a> {
    pub(crate) sketches: &'a [Sketch],
    pub(crate) groups: &'a [DesignConstructionOperandGroup],
    pub(crate) places: &'a HashMap<String, LimitPlaces>,
    pub(crate) withdrawn: &'a Withdrawn,
    pub(crate) naming_spaces: &'a [DesignComponentNamingSpace],
    pub(crate) scopes: &'a [DesignParameterScope],
    pub(crate) order: OrderRecords<'a>,
    pub(crate) histories: &'a [AsmHistory],
    pub(crate) scope_histories: &'a ScopeHistories,
    pub(crate) linear_tolerance: f64,
    pub(crate) angular_tolerance: f64,
}

pub(crate) type LimitFaces = Vec<(String, DesignExtrudeLimitFace)>;

/// A limit of an Extrude that selects a face, with the stored offset, which is
/// `None` where it does not read.
#[derive(Clone, Copy)]
enum FaceLimit {
    Start(Option<f64>),
    End(Option<f64>),
}

pub(crate) type Withdrawn = HashMap<String, i64>;

pub(crate) fn is_elsewhere(group: &str, places: &HashMap<String, LimitPlaces>) -> bool {
    places.get(group).is_some_and(LimitPlaces::elsewhere)
}

/// holds the same faces in each occurrence, so [`bind`] can place them. A face
/// that an operand of a group of another component selects without a reference
/// to it is a face of the wrong body, and the result does not hold it. A start
/// keeps such a face, for a pick whose occurrence the design does not hold.
pub(crate) fn withdraw(
    operands: &mut [DesignFaceOperand],
    groups: &[DesignConstructionOperandGroup],
    places: &HashMap<String, LimitPlaces>,
) -> Withdrawn {
    let mut withdrawn = Withdrawn::new();
    for group in groups {
        let Some(places) = places.get(&group.id) else {
            continue;
        };
        for operand in operands
            .iter_mut()
            .filter(|operand| selects_for(operand, group))
        {
            if !places.same_component() {
                let is_start = group.extrude_face_role() == Some(DesignExtrudeFaceRole::Start);
                if !is_start && !names_own_face(operand) {
                    clear(operand);
                }
                continue;
            }
            if let Some(slot) = selected_slot(operand) {
                withdrawn.insert(operand.id.clone(), slot);
            }
            clear(operand);
        }
    }
    withdrawn
}

fn selected_slot(operand: &DesignFaceOperand) -> Option<i64> {
    match operand.resolved_face_slots[..] {
        [slot] => Some(slot),
        [] => operand
            .resolved_active_face
            .as_ref()
            .and_then(|face| stable_ref(face.as_str())),
        _ => None,
    }
}

pub(super) fn clear(operand: &mut DesignFaceOperand) {
    operand.resolved_face_slots.clear();
    operand.resolved_active_face = None;
}

/// Whether a reference of the recipe of `operand` names a face of the history
/// of the Extrude.
fn names_own_face(operand: &DesignFaceOperand) -> bool {
    operand
        .recipe_references
        .iter()
        .any(|reference| !effective_faces(reference).is_empty())
}

fn selects_for(operand: &DesignFaceOperand, group: &DesignConstructionOperandGroup) -> bool {
    super::in_group(operand, group)
}

/// The face in another occurrence that each start or termination group of
/// `extrusions` selects. A face of another component is read where no reference
/// of its recipe names a face of the history of the Extrude, and where
/// [`confirm`] confirms it. The operand of an end with such a recipe keeps no
/// face of that history, and neither does one that selects in another
/// occurrence of the component of the Extrude. A confirmed end keeps its copy
/// there, for a pick whose occurrence the design does not hold.
pub(crate) fn bind(
    extrusions: &[Extrusion<'_>],
    operands: &mut [DesignFaceOperand],
    inputs: &Inputs<'_>,
    losses: &mut Vec<LossNote>,
) -> Result<LimitFaces, CodecError> {
    let mut found = Vec::new();
    if inputs.places.is_empty() {
        return Ok(found);
    }
    let ordinals = crate::design::features::ordinals(inputs.scopes, inputs.order);
    for extrusion in extrusions {
        for (group, limit) in inputs
            .start(extrusion)
            .into_iter()
            .chain(inputs.ends(extrusion))
        {
            let Some(places) = inputs.places.get(&group.id) else {
                continue;
            };
            let members = operands
                .iter_mut()
                .filter(|operand| selects_for(operand, group));
            let Some(operand) = sole(members) else {
                continue;
            };
            let face = inputs.face(
                extrusion,
                (group, places, limit),
                operand,
                &ordinals,
                losses,
            )?;
            // A start in another component keeps the face of its own one, for a
            // pick whose occurrence the design does not hold.
            let is_end = matches!(limit, FaceLimit::End(_));
            if places.elsewhere() || is_end && !names_own_face(operand) {
                clear(operand);
            }
            if let Some(end) = &places.confirmed {
                operand.resolved_face_slots.extend(end.own_copy);
            }
            if let Some(face) = face {
                found.push((extrusion.scope.id.clone(), face));
            }
        }
    }
    Ok(found)
}

pub(crate) fn state(scopes: &mut [DesignParameterScope], faces: LimitFaces) {
    super::apply_extrude_state(scopes, faces, |extrude, face| {
        extrude.extrude_limit_faces.push(face);
    });
}

/// The places of `inputs`, where the end of a one-sided Extrude is confirmed
/// whose recipe names a face of the history of the Extrude, and also names a
/// face of the other component with which a stored end cap agrees. An end whose
/// operand selects no face in the history of the Extrude, and whose recipe
/// names no face there with which a stored plane agrees, is in the other
/// component too, where its recipe names a face there. The cap of one side can
/// lie in the plane of the end of the other, so the one proof of an end of a
/// two-sided Extrude is a face that the Extrude makes on the spline surface of
/// the target. The operand of a confirmed end keeps no face until [`bind`] gives
/// back the copy of the target that the history of the Extrude can hold.
pub(crate) fn confirm(
    extrusions: &[Extrusion<'_>],
    operands: &mut [DesignFaceOperand],
    inputs: &Inputs<'_>,
    losses: &mut Vec<LossNote>,
) -> Result<HashMap<String, LimitPlaces>, CodecError> {
    let mut confirmed = inputs.places.clone();
    if confirmed.is_empty() {
        return Ok(confirmed);
    }
    let ordinals = crate::design::features::ordinals(inputs.scopes, inputs.order);
    for extrusion in extrusions {
        let one_sided = matches!(extrusion.travel.sides, TravelSides::One(_));
        for (group, limit) in inputs.ends(extrusion) {
            let Some(places) = confirmed.get_mut(&group.id) else {
                continue;
            };
            let members = operands
                .iter_mut()
                .filter(|operand| selects_for(operand, group));
            let Some(operand) = sole(members) else {
                continue;
            };
            if places.same_component() || !names_own_face(operand) {
                continue;
            }
            let mut charged = Vec::new();
            let read = (group, &*places, limit);
            let face = inputs.entered_face(extrusion, read, operand, &ordinals, &mut charged)?;
            let own = selected_slot(operand);
            let selects_none =
                operand.resolved_face_slots.is_empty() && operand.resolved_active_face.is_none();
            let unproven =
                || one_sided && selects_none && !inputs.ends_at_named(extrusion, operand, limit);
            let confirms = |face: &DesignExtrudeLimitFace| one_sided || is_spline(face);
            if face.is_some_and(|(face, agrees)| agrees && confirms(&face) || unproven()) {
                places.confirmed = Some(ConfirmedEnd {
                    own_copy: own.filter(|slot| inputs.ends_at_own(extrusion, *slot, limit)),
                });
                clear(operand);
            } else {
                losses.append(&mut charged);
            }
        }
    }
    Ok(confirmed)
}

impl Inputs<'_> {
    /// The groups of the faces that end `extrusion`, with their offsets.
    fn ends(&self, extrusion: &Extrusion<'_>) -> Vec<(&DesignConstructionOperandGroup, FaceLimit)> {
        let ends = match &extrusion.travel.sides {
            TravelSides::One(end) => [Some(end), None],
            TravelSides::Two(first, second) => [Some(first), Some(second)],
            TravelSides::Symmetric(_) | TravelSides::Unread => [None, None],
        };
        ends.into_iter()
            .flatten()
            .filter_map(|end| match end {
                TravelEnd::Faces { group, offset } => {
                    let group = sole(self.groups.iter().filter(|held| held.id == *group))?;
                    Some((group, FaceLimit::End(*offset)))
                }
                _ => None,
            })
            .collect()
    }

    /// Whether a stored end cap of `extrusion` agrees with the face `slot` of
    /// the state before it, in its own component.
    fn ends_at_own(&self, extrusion: &Extrusion<'_>, slot: i64, limit: FaceLimit) -> bool {
        let read = || {
            let FaceLimit::End(offset) = limit else {
                return None;
            };
            let state = extrude_selection_state(
                extrusion.scope,
                self.scope_histories.of(&extrusion.scope.id),
                self.histories,
            )?;
            let history = &self.histories[state.history];
            let before = history.topology(&history.states()[state.previous])?;
            let target = end_plane(&before, slot, offset?)?;
            Some(self.ends_at(&self.caps(extrusion), target, offset?))
        };
        read().unwrap_or_default()
    }

    /// Whether a plane that `extrusion` makes or changes agrees, as its end,
    /// with a face of the state before it that `operand` names in its own
    /// component. The plane where the Extrude starts is none, where it reads.
    fn ends_at_named(
        &self,
        extrusion: &Extrusion<'_>,
        operand: &DesignFaceOperand,
        limit: FaceLimit,
    ) -> bool {
        let read = || {
            let FaceLimit::End(Some(offset)) = limit else {
                return None;
            };
            let frame = profile_frame(&extrusion.profile, self.sketches)?;
            let normal = frame.normal.get();
            let sweep = normal.unit()?;
            let height = extrusion.travel.start_height();
            let start = height.map(|height| frame.origin.get().translated(normal, height));
            let state = extrude_selection_state(
                extrusion.scope,
                self.scope_histories.of(&extrusion.scope.id),
                self.histories,
            )?;
            let history = &self.histories[state.history];
            let current = &history.states()[state.state];
            let previous = &history.states()[state.previous];
            let (before, after) = history.topology(previous).zip(history.topology(current))?;
            let tolerances = (self.linear_tolerance, self.angular_tolerance);
            let caps = changed_faces(history, current, previous)?
                .into_iter()
                .filter_map(|slot| exact_plane(&after, slot))
                .filter(|cap| {
                    start.is_none_or(|start| crosses_travel(cap, start, sweep, tolerances))
                })
                .cloned()
                .collect::<Vec<_>>();
            let mut named = operand
                .recipe_references
                .iter()
                .flat_map(effective_faces)
                .filter_map(|face| stable_ref(face.as_str()));
            Some(named.any(|slot| {
                end_plane(&before, slot, offset)
                    .is_some_and(|target| self.ends_at(&caps, target, offset))
            }))
        };
        read().unwrap_or_default()
    }

    /// The one start group of `extrusion`, and its offset.
    fn start(
        &self,
        extrusion: &Extrusion<'_>,
    ) -> Option<(&DesignConstructionOperandGroup, FaceLimit)> {
        let scope = extrusion.scope;
        let group = sole(self.groups.iter().filter(|group| {
            group.scope_record_index == scope.record_index
                && native_stream(&group.id) == native_stream(&scope.id)
                && group.extrude_face_role() == Some(DesignExtrudeFaceRole::Start)
        }))?;
        let offset = match extrusion.travel.start {
            TravelStart::Faces { offset, .. } => Some(offset),
            _ => None,
        };
        Some((group, FaceLimit::Start(offset)))
    }

    fn face(
        &self,
        extrusion: &Extrusion<'_>,
        (group, places, limit): (&DesignConstructionOperandGroup, &LimitPlaces, FaceLimit),
        operand: &DesignFaceOperand,
        ordinals: &ScopeOrder<'_>,
        losses: &mut Vec<LossNote>,
    ) -> Result<Option<DesignExtrudeLimitFace>, CodecError> {
        if names_own_face(operand) && !places.elsewhere() {
            return Ok(None);
        }
        if places.same_component() {
            let withdrawn = self.withdrawn.get(&operand.id).copied();
            let state = extrude_selection_state(
                extrusion.scope,
                self.scope_histories.of(&extrusion.scope.id),
                self.histories,
            );
            if let Some(state) = state {
                let history = &self.histories[state.history];
                let entered = (history, &history.states()[state.previous]);
                let limit = (group, places, limit);
                let face = self.face_in(entered, extrusion, limit, (operand, withdrawn), losses)?;
                if let Some((face, _)) = face {
                    return Ok(Some(face));
                }
            }
        }
        let face =
            self.entered_face(extrusion, (group, places, limit), operand, ordinals, losses)?;
        Ok(face.map(|(face, _)| face))
    }

    fn entered_face(
        &self,
        extrusion: &Extrusion<'_>,
        (group, places, limit): (&DesignConstructionOperandGroup, &LimitPlaces, FaceLimit),
        operand: &DesignFaceOperand,
        ordinals: &ScopeOrder<'_>,
        losses: &mut Vec<LossNote>,
    ) -> Result<Option<(DesignExtrudeLimitFace, bool)>, CodecError> {
        match self.entered(extrusion.scope, places, ordinals) {
            Some(entered) => self.face_in(
                entered,
                extrusion,
                (group, places, limit),
                (operand, None),
                losses,
            ),
            None => Ok(None),
        }
    }

    /// The face of a limit in `state`, and whether the stored caps of the
    /// Extrude agree with its plane, or a face that it makes with its spline
    /// surface.
    fn face_in(
        &self,
        (history, state): (&AsmHistory, &AsmDeltaState),
        extrusion: &Extrusion<'_>,
        (group, places, limit): (&DesignConstructionOperandGroup, &LimitPlaces, FaceLimit),
        (operand, withdrawn): (&DesignFaceOperand, Option<i64>),
        losses: &mut Vec<LossNote>,
    ) -> Result<Option<(DesignExtrudeLimitFace, bool)>, CodecError> {
        let Some((brep_source, topology)) =
            historical_brep_source(&history.id).zip(history.topology(state))
        else {
            return Ok(None);
        };
        let mut named_operand = operand.clone();
        let mut recipes = RecipeTopologyCache::default();
        for reference in &mut named_operand.recipe_references {
            bind_historical_recipe_reference_candidates(reference, &topology, &mut recipes)?;
        }
        let named = named_faces(&named_operand, &topology);
        let placement = places.target.place.placement_in(&places.own.place);
        let caps = match limit {
            FaceLimit::Start(_) => self.new_planes(extrusion),
            FaceLimit::End(_) => self.caps(extrusion),
        };
        let splines = std::cell::OnceCell::new();
        let agrees = |slot| {
            let placement = placement?;
            match limit {
                FaceLimit::Start(offset) => {
                    let start = moved(outward_plane(&topology, slot)?, placement)?;
                    self.starts_at(extrusion, &caps, start, offset?)
                }
                FaceLimit::End(offset) => {
                    let offset = offset?;
                    if let Some(surface) = spline_end::of_face(&topology, slot) {
                        let shown = splines.get_or_init(|| self.splines(extrusion));
                        let ends = shown.end_on(surface, placement, self.linear_tolerance);
                        return Some(offset == 0.0 && ends);
                    }
                    let target = moved(end_plane(&topology, slot, offset)?, placement)?;
                    Some(self.ends_at(&caps, target, offset))
                }
            }
        };
        // The names stand in front of the nodes, so they read where the nodes
        // do not.
        let fully_named = if named.is_empty() && !places.same_component() {
            let work = WorkBudget::new(MAX_FACE_RECIPE_MATCH_WORK);
            match faces_with_full_name(&named_operand, &topology, &work) {
                Ok(faces) => faces,
                Err(BudgetExhausted) => {
                    losses.push(crate::history::deleted_named_face::work_exceeded(operand));
                    BTreeSet::new()
                }
            }
        } else {
            BTreeSet::new()
        };
        let candidates = if named.is_empty() {
            fully_named.iter().copied().chain(withdrawn).collect()
        } else {
            named.clone()
        };
        let agreeing = candidates
            .iter()
            .copied()
            .filter(|slot| agrees(*slot).unwrap_or_default())
            .collect::<BTreeSet<_>>();
        let confirmed = sole(agreeing.iter().copied());
        let recipe_index = std::cell::OnceCell::new();
        let recipes = || recipe_index.get_or_init(|| FaceRecipeIndex::new(&topology));
        let slot = confirmed
            .or_else(|| withdrawn.filter(|slot| candidates.contains(slot)))
            .or_else(|| sole(named.iter().chain(&fully_named).copied()))
            .or_else(|| {
                let work = WorkBudget::new(MAX_FACE_RECIPE_MATCH_WORK);
                match recipes().resolve_own_name(&named_operand, &topology, &work) {
                    Ok(face) => face,
                    Err(BudgetExhausted) => {
                        losses.push(crate::history::deleted_named_face::work_exceeded(operand));
                        None
                    }
                }
            })
            .or_else(|| {
                let work = WorkBudget::new(MAX_FACE_RECIPE_MATCH_WORK);
                // The nodes compare the named faces. Where they do not read,
                // every named face is equal.
                let equal = if !agreeing.is_empty() {
                    &agreeing
                } else if named.is_empty() {
                    &fully_named
                } else {
                    &named
                };
                let mut closest = match recipes().closest_named_faces(&named_operand, equal, &work)
                {
                    Ok(closest) => closest,
                    Err(BudgetExhausted) => {
                        losses.push(crate::history::deleted_named_face::work_exceeded(operand));
                        return None;
                    }
                };
                if closest.is_empty() {
                    closest.extend(if agreeing.is_empty() {
                        &fully_named
                    } else {
                        &agreeing
                    });
                }
                let tolerances = (self.linear_tolerance, self.angular_tolerance);
                equal_target(&closest, &BTreeSet::new(), &topology, tolerances)
            })
            .or(withdrawn);
        let sample = slot.and_then(|slot| {
            topology
                .face_samples
                .iter()
                .find(|sample| sample.face == slot)
        });
        let Some(sample) = sample else {
            return Ok(None);
        };
        let agrees = agreeing.contains(&sample.face);
        let face = DesignExtrudeLimitFace {
            group_record_index: group.record_index,
            record_index: operand.record_index(),
            own: places.own.place.clone(),
            target: places.target.place.clone(),
            brep_source: brep_source.to_owned(),
            state_id: state.state_id,
            face: crate::history::input_states::face(sample),
            by_own_name: confirmed.is_none(),
        };
        Ok(Some((face, agrees)))
    }

    /// The history of the component that `places` names second, and its state
    /// before `scope`.
    fn entered(
        &self,
        scope: &DesignParameterScope,
        places: &LimitPlaces,
        ordinals: &ScopeOrder<'_>,
    ) -> Option<(&AsmHistory, &AsmDeltaState)> {
        let component = component_of_context(
            native_stream(&scope.id),
            places.target.context.as_str(),
            self.naming_spaces,
        )?;
        let position = component.history(document_prefix(&scope.id), self.histories)?;
        let history = &self.histories[position];
        Some((history, self.entered_state(scope, history, ordinals)?))
    }

    /// The state of `history` before `scope`. A history to which no scope with a
    /// known position commits has its one state with faces.
    fn entered_state<'h>(
        &self,
        scope: &DesignParameterScope,
        history: &'h AsmHistory,
        ordinals: &ScopeOrder<'_>,
    ) -> Option<&'h AsmDeltaState> {
        let stream = native_stream(&scope.id)?;
        let position = ordinals.item_position(stream, scope.record_index)?;
        let mut last: Option<(u64, Option<i64>)> = None;
        for other in self.in_stream(stream) {
            let bound = self.history_of(stream, other);
            if bound.is_some_and(|bound| bound != history.id) {
                continue;
            }
            let Some(at) = self.position(stream, other, ordinals) else {
                if other.component_unread && bound.is_some() {
                    return None;
                }
                continue;
            };
            if at >= position || last.is_some_and(|(held, _)| held > at) {
                continue;
            }
            let is_item = ordinals.is_item(stream, other.record_index);
            let state = match other.history_state_id() {
                Some(id) if history.states().iter().any(|state| state.state_id == id) => {
                    let commits =
                        bound.is_some() || unique_history_state(self.histories, id).is_some();
                    (commits && (is_item || has_current_result(other))).then_some(id)
                }
                _ if !is_item && bound.is_some() => None,
                _ => continue,
            };
            last = Some(match last {
                Some((held, highest)) if held == at => (
                    at,
                    highest
                        .zip(state)
                        .map(|(highest, state)| highest.max(state)),
                ),
                _ => (at, state),
            });
        }
        let Some((_, state_id)) = last else {
            return self.unedited_state(stream, history, ordinals);
        };
        let state_id = state_id?;
        sole(
            history
                .states()
                .iter()
                .filter(|state| state.state_id == state_id),
        )
    }

    /// The one state with faces of `history`, to which no scope of `stream`
    /// commits but one that makes this state and has no known position: the
    /// state of a body that the design holds without an edit.
    fn unedited_state<'h>(
        &self,
        stream: &str,
        history: &'h AsmHistory,
        ordinals: &ScopeOrder<'_>,
    ) -> Option<&'h AsmDeltaState> {
        let state = sole(history.states().iter().filter(|state| {
            history
                .topology(state)
                .is_some_and(|topology| !topology.faces.is_empty())
        }))?;
        let edited = self.in_stream(stream).any(|scope| {
            let stores = scope.history_state_id() == Some(state.state_id);
            match self.history_of(stream, scope) {
                Some(bound) if bound == history.id => {
                    !stores
                        || !has_current_result(scope)
                        || self.position(stream, scope, ordinals).is_some()
                }
                Some(_) => false,
                None => stores,
            }
        });
        (!edited).then_some(state)
    }

    fn in_stream<'s>(&'s self, stream: &'s str) -> impl Iterator<Item = &'s DesignParameterScope> {
        self.scopes
            .iter()
            .filter(move |scope| native_stream(&scope.id) == Some(stream))
    }

    fn history_of(&self, stream: &str, scope: &DesignParameterScope) -> Option<&str> {
        let bound = |scope: &DesignParameterScope| self.scope_histories.of(&scope.id);
        bound(scope).or_else(|| {
            let collection = scope.component_item?.collection.value;
            let mut histories = self
                .in_stream(stream)
                .filter(|other| {
                    other
                        .component_item
                        .is_some_and(|created| created.collection.value == collection)
                })
                .filter_map(bound);
            let first = histories.next()?;
            histories.all(|other| other == first).then_some(first)
        })
    }

    fn position(
        &self,
        stream: &str,
        scope: &DesignParameterScope,
        ordinals: &ScopeOrder<'_>,
    ) -> Option<u64> {
        let listed = |record| ordinals.item_position(stream, record);
        listed(scope.record_index).or_else(|| {
            if !can_change_bodies(scope) {
                return None;
            }
            self.in_stream(stream)
                .filter(|other| other.linked_scopes.contains(&scope.record_index))
                .find_map(|other| listed(other.record_index))
                .or_else(|| {
                    let item = u64::from(scope.component_item?.item.value);
                    ordinals.items.get(&(stream, item)).copied()
                })
        })
    }

    /// its new planes away from its start. There is none where the start is no
    /// plane of a sketch.
    fn caps(&self, extrusion: &Extrusion<'_>) -> Vec<AsmHistoricalPlane> {
        let Some(frame) = profile_frame(&extrusion.profile, self.sketches) else {
            return Vec::new();
        };
        let normal = frame.normal.get();
        let (Some(sweep), Some(height)) = (normal.unit(), extrusion.travel.start_height()) else {
            return Vec::new();
        };
        let start = frame.origin.get().translated(normal, height);
        let tolerances = (self.linear_tolerance, self.angular_tolerance);
        let mut planes = self.new_planes(extrusion);
        planes.retain(|plane| crosses_travel(plane, start, sweep, tolerances));
        planes
    }

    /// The planes across the travel of `extrusion` of the faces that it makes
    /// or changes, in the frame of its component. A plane in which it changes
    /// or removes a face of the state before it is none, because that face can
    /// lie there without a cap.
    fn new_planes(&self, extrusion: &Extrusion<'_>) -> Vec<AsmHistoricalPlane> {
        let read = || -> Option<Vec<AsmHistoricalPlane>> {
            let frame = profile_frame(&extrusion.profile, self.sketches)?;
            let sweep = frame.normal.get().unit()?;
            let state = extrude_selection_state(
                extrusion.scope,
                self.scope_histories.of(&extrusion.scope.id),
                self.histories,
            )?;
            let history = &self.histories[state.history];
            let current = &history.states()[state.state];
            let previous = &history.states()[state.previous];
            let (before, after) = history.topology(previous).zip(history.topology(current))?;
            let earlier = history
                .interval(current, previous.state_id)?
                .transitions()
                .map(|transition| &transition.topology.faces)
                .flat_map(|faces| faces.updated.iter().chain(&faces.deleted))
                .filter_map(|slot| exact_plane(&before, *slot))
                .collect::<Vec<_>>();
            let across = |plane: &AsmHistoricalPlane| {
                super::aligned(plane.normal, sweep, self.angular_tolerance)
            };
            let planes = changed_faces(history, current, previous)?
                .into_iter()
                .filter_map(|slot| exact_plane(&after, slot))
                .filter(|plane| across(plane))
                .filter(|cap| {
                    !earlier.iter().any(|plane| {
                        across(plane)
                            && plane.origin.vector_from(cap.origin).dot(sweep).abs()
                                <= self.linear_tolerance
                    })
                })
                .cloned()
                .collect();
            Some(planes)
        };
        read().unwrap_or_default()
    }

    fn ends_at(
        &self,
        caps: &[AsmHistoricalPlane],
        (origin, normal): (Point3, Vector3),
        offset: f64,
    ) -> bool {
        caps.iter().any(|cap| {
            let height = cap.origin.vector_from(origin).dot(normal);
            super::aligned(cap.normal, normal, self.angular_tolerance)
                && (height - offset).abs() <= self.linear_tolerance
        })
    }

    /// Whether `extrusion` runs from the plane at a point with an outward
    /// normal, moved by `offset` along that normal: one of `caps`, planes
    /// across the travel, lies there, and one lies at the stored distance from
    /// there in the direction of the travel. `None` where the plane does not
    /// lie across the travel, or where the extent is no distance on one side,
    /// which alone states both planes.
    fn starts_at(
        &self,
        extrusion: &Extrusion<'_>,
        caps: &[AsmHistoricalPlane],
        (origin, outward): (Point3, Vector3),
        offset: f64,
    ) -> Option<bool> {
        let TravelSides::One(TravelEnd::Distance { length, .. }) = extrusion.travel.sides else {
            return None;
        };
        let frame = profile_frame(&extrusion.profile, self.sketches)?;
        let sweep = frame.normal.get().unit()?;
        let travel = extrusion.travel.sign()? * length;
        if !super::aligned(outward, sweep, self.angular_tolerance) {
            return None;
        }
        let has_cap = |height: f64| {
            caps.iter().any(|cap| {
                (cap.origin.vector_from(origin).dot(sweep) - height).abs() <= self.linear_tolerance
            })
        };
        let start = crate::history::extrude_face_offset::along_travel(
            cadmpeg_ir::scalar::Length::new(offset)?,
            outward,
            sweep,
            self.angular_tolerance,
        )?
        .get();
        Some(has_cap(start) && has_cap(start + travel))
    }
}

/// Whether the state that `scope` stores holds a current result.
fn has_current_result(scope: &DesignParameterScope) -> bool {
    scope
        .tail_flags
        .is_none_or(|flags| !flags.no_result && !flags.rolled_back)
}

fn is_spline(face: &DesignExtrudeLimitFace) -> bool {
    matches!(face.face.witness.surface, Some(InlineSurface::Nurbs(_)))
}

/// The plane of the face `slot` that ends an Extrude at `offset` from it. The
/// offset runs along the outward normal.
fn end_plane(
    topology: &AsmHistoricalTopology,
    slot: i64,
    offset: f64,
) -> Option<(Point3, Vector3)> {
    let plane = exact_plane(topology, slot)?;
    let normal = if offset == 0.0 {
        plane.normal
    } else {
        outward_plane(topology, slot)?.1
    };
    Some((plane.origin, normal))
}

fn outward_plane(topology: &AsmHistoricalTopology, slot: i64) -> Option<(Point3, Vector3)> {
    let sample = topology
        .face_samples
        .iter()
        .find(|sample| sample.face == slot)?;
    let (origin, normal) = topology_rows::outward_plane(sample)?;
    Some((origin, *normal.as_raw()))
}

fn moved((point, normal): (Point3, Vector3), placement: Transform) -> Option<(Point3, Vector3)> {
    let point = placement.apply_point(point)?;
    let normal = placement.apply_normal(normal)?;
    Some((point.get(), *normal.as_raw()))
}

#[cfg(test)]
mod tests;
