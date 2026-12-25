// SPDX-License-Identifier: Apache-2.0
//! Bind the Extrude terminations that select a face of another component, or of
//! another occurrence of the same component.

use std::collections::{BTreeSet, HashMap};

use cadmpeg_core::decode::WorkBudget;
use cadmpeg_core::CodecError;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::transform::Transform;

use super::{changed_faces, crosses_travel, equal_target, exact_plane, profile_frame, sole};
use crate::design::decode::operands::limit_places::LimitPlaces;
use crate::design::extrude_travel::{TravelEnd, TravelSides};
use crate::design::extrusions::Extrusion;
use crate::design::feature_project::scope_order::ScopeOrder;
use crate::design::sketches::Sketch;
use crate::history::body_closures::stable_ref;
use crate::history::brep_source::historical_brep_source;
use crate::history::combine_tools::component_of_context;
use crate::history::face_operand_history::bind_historical_recipe_reference_candidates;
use crate::history::face_recipe::own_name::named_faces;
use crate::history::face_recipe::{FaceRecipeIndex, MAX_FACE_RECIPE_MATCH_WORK};
use crate::history::face_resolution::effective_faces;
use crate::history::face_selections::extrude_selection_state;
use crate::history::recipe_index::RecipeTopologyCache;
use crate::history_records::states::unique_history_state;
use crate::history_records::{
    AsmDeltaState, AsmHistoricalPlane, AsmHistoricalTopology, AsmHistory, HistoricalFaceSurface,
};
use crate::ids::{document_prefix, native_stream};
use crate::records::entity_header::DesignFeatureTimeline;
use crate::records::feature::component_item::can_change_bodies;
use crate::records::feature::extrude::limit_face::DesignExtrudeLimitFace;
use crate::records::feature::scope::{DesignParameterScope, DesignScopePayloadMut};
use crate::records::recipes::DesignComponentNamingSpace;
use crate::records::topology::construction::DesignConstructionOperandGroup;
use crate::records::topology::extrude_selection::DesignExtrudeFaceRole;
use crate::records::topology::face::DesignFaceOperand;

pub(crate) struct Inputs<'a> {
    pub(crate) sketches: &'a [Sketch],
    pub(crate) groups: &'a [DesignConstructionOperandGroup],
    /// The two components of each group that selects in another component.
    pub(crate) places: &'a HashMap<String, LimitPlaces>,
    /// The faces that [`withdraw`] took from operands.
    pub(crate) withdrawn: &'a Withdrawn,
    pub(crate) naming_spaces: &'a [DesignComponentNamingSpace],
    pub(crate) scopes: &'a [DesignParameterScope],
    pub(crate) timelines: &'a [DesignFeatureTimeline],
    pub(crate) histories: &'a [AsmHistory],
    pub(crate) scope_histories: &'a HashMap<String, String>,
    pub(crate) linear_tolerance: f64,
    pub(crate) angular_tolerance: f64,
}

/// The limit faces that lie in other components, each with the id of its
/// Extrude scope.
pub(crate) type LimitFaces = Vec<(String, DesignExtrudeLimitFace)>;

/// A limit of an Extrude that selects a face, with the stored offset, which is
/// `None` where it does not read.
#[derive(Clone, Copy)]
enum FaceLimit {
    Start(Option<f64>),
    End(Option<f64>),
}

/// By operand, the one face of the state before the Extrude that the operand
/// selected in the occurrence of the Extrude.
pub(crate) type Withdrawn = HashMap<String, i64>;

/// Whether `group` selects in another occurrence of the component that the
/// Extrude works in. A face that its recipe names in the history of the Extrude
/// then has another place than in the occurrence of the Extrude.
pub(crate) fn is_elsewhere(group: &str, places: &HashMap<String, LimitPlaces>) -> bool {
    places.get(group).is_some_and(LimitPlaces::same_component)
}

/// Clear the faces that operands select in the occurrence of the Extrude for a
/// group that selects elsewhere, before a rule charges or uses them. The body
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
            let selected = match operand.resolved_face_slots[..] {
                [slot] => Some(slot),
                [] => operand
                    .resolved_active_face
                    .as_ref()
                    .and_then(|face| stable_ref(face.as_str())),
                _ => None,
            };
            if let Some(slot) = selected {
                withdrawn.insert(operand.id.clone(), slot);
            }
            clear(operand);
        }
    }
    withdrawn
}

/// Clear the face that `operand` selects.
fn clear(operand: &mut DesignFaceOperand) {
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

/// Whether `operand` is a member of `group`.
fn selects_for(operand: &DesignFaceOperand, group: &DesignConstructionOperandGroup) -> bool {
    operand.scope_record_index == group.scope_record_index
        && operand.group_record_index() == Some(group.record_index)
        && native_stream(&operand.id) == native_stream(&group.id)
}

/// The face in another occurrence that each start or termination group of
/// `extrusions` selects. A face of another component is read where no reference
/// of its recipe names a face of the history of the Extrude. The operand of an
/// end with such a recipe keeps no face of that history, and neither does one
/// that selects in another occurrence of the component of the Extrude.
pub(crate) fn bind(
    extrusions: &[Extrusion<'_>],
    operands: &mut [DesignFaceOperand],
    inputs: &Inputs<'_>,
) -> Result<LimitFaces, CodecError> {
    let mut found = Vec::new();
    if inputs.places.is_empty() {
        return Ok(found);
    }
    let ordinals = crate::design::features::ordinals(inputs.scopes, inputs.timelines);
    for extrusion in extrusions {
        let ends = match &extrusion.travel.sides {
            TravelSides::One(end) => [Some(end), None],
            TravelSides::Two(first, second) => [Some(first), Some(second)],
            TravelSides::Symmetric(_) | TravelSides::Unread => [None, None],
        };
        let ends = ends.into_iter().flatten().filter_map(|end| match end {
            TravelEnd::Faces { group, offset } => {
                let group = sole(inputs.groups.iter().filter(|held| held.id == *group))?;
                Some((group, FaceLimit::End(*offset)))
            }
            _ => None,
        });
        for (group, limit) in inputs.start(extrusion).into_iter().chain(ends) {
            let Some(places) = inputs.places.get(&group.id) else {
                continue;
            };
            let members = operands
                .iter_mut()
                .filter(|operand| selects_for(operand, group));
            let Some(operand) = sole(members) else {
                continue;
            };
            let face = inputs.face(extrusion, (group, places, limit), operand, &ordinals)?;
            // A start in another component keeps the face of its own one, for a
            // pick whose occurrence the design does not hold.
            let is_end = matches!(limit, FaceLimit::End(_));
            if places.same_component() || is_end && !names_own_face(operand) {
                clear(operand);
            }
            if let Some(face) = face {
                found.push((extrusion.scope.id.clone(), face));
            }
        }
    }
    Ok(found)
}

/// State `faces` on their scopes.
pub(crate) fn state(scopes: &mut [DesignParameterScope], faces: LimitFaces) {
    for (id, face) in faces {
        let Some(scope) = scopes.iter_mut().find(|scope| scope.id == id) else {
            continue;
        };
        if let DesignScopePayloadMut::Extrude(Some(extrude)) = scope.payload_mut() {
            extrude.extrude_limit_faces.push(face);
        }
    }
}

impl Inputs<'_> {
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
    ) -> Result<Option<DesignExtrudeLimitFace>, CodecError> {
        if names_own_face(operand) && !places.same_component() {
            return Ok(None);
        }
        if places.same_component() {
            let withdrawn = self.withdrawn.get(&operand.id).copied();
            let state =
                extrude_selection_state(extrusion.scope, self.scope_histories, self.histories);
            if let Some(state) = state {
                let history = &self.histories[state.history];
                let entered = (history, &history.states()[state.previous]);
                let limit = (group, places, limit);
                let face = self.face_in(entered, extrusion, limit, (operand, withdrawn))?;
                if face.is_some() {
                    return Ok(face);
                }
            }
        }
        let entered = component_of_context(
            native_stream(&group.id),
            places.target.context.as_str(),
            self.naming_spaces,
        )
        .and_then(|component| component.history(document_prefix(&group.id), self.histories))
        .and_then(|position| {
            let history = &self.histories[position];
            Some((
                history,
                self.entered_state(extrusion.scope, history, ordinals)?,
            ))
        });
        match entered {
            Some(entered) => {
                self.face_in(entered, extrusion, (group, places, limit), (operand, None))
            }
            None => Ok(None),
        }
    }

    /// The face that `operand` selects in `state` of `history`. `withdrawn` is
    /// the face of this state that the operand selected in the occurrence of
    /// the Extrude.
    fn face_in(
        &self,
        (history, state): (&AsmHistory, &AsmDeltaState),
        extrusion: &Extrusion<'_>,
        (group, places, limit): (&DesignConstructionOperandGroup, &LimitPlaces, FaceLimit),
        (operand, withdrawn): (&DesignFaceOperand, Option<i64>),
    ) -> Result<Option<DesignExtrudeLimitFace>, CodecError> {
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
        // No cap confirms a face at an offset that is unread, or at one from a
        // face whose outward normal is unread.
        let agrees = |slot| {
            let placement = placement?;
            match limit {
                FaceLimit::Start(offset) => {
                    let start = moved(outward_plane(&topology, slot)?, placement)?;
                    self.starts_at(extrusion, &caps, start, offset?)
                }
                FaceLimit::End(offset) => {
                    let offset = offset?;
                    let plane = exact_plane(&topology, slot)?;
                    let normal = if offset == 0.0 {
                        plane.normal
                    } else {
                        outward_plane(&topology, slot)?.1
                    };
                    let target = moved((plane.origin, normal), placement)?;
                    Some(self.ends_at(&caps, target, offset))
                }
            }
        };
        let candidates = if named.is_empty() {
            withdrawn.into_iter().collect()
        } else {
            named.clone()
        };
        let confirmed = sole(
            candidates
                .iter()
                .copied()
                .filter(|slot| agrees(*slot).unwrap_or_default()),
        );
        let slot = confirmed
            .or_else(|| withdrawn.filter(|slot| candidates.contains(slot)))
            .or_else(|| sole(named.iter().copied()))
            .or_else(|| {
                let work = WorkBudget::new(MAX_FACE_RECIPE_MATCH_WORK);
                FaceRecipeIndex::new(&topology)
                    .resolve_own_name(&named_operand, &topology, &work)
                    .ok()?
            })
            .or_else(|| {
                if !places.same_component() {
                    return None;
                }
                let work = WorkBudget::new(MAX_FACE_RECIPE_MATCH_WORK);
                let closest = FaceRecipeIndex::new(&topology)
                    .closest_named_faces(&named_operand, &named, &work)
                    .ok()?;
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
        Ok(Some(DesignExtrudeLimitFace {
            group_record_index: group.record_index,
            record_index: operand.record_index(),
            own: places.own.place.clone(),
            target: places.target.place.clone(),
            brep_source: brep_source.to_owned(),
            state_id: state.state_id,
            face: crate::history::input_states::face(sample),
            by_own_name: confirmed.is_none(),
        }))
    }

    /// The state of `history` before `scope`: that of the last timeline item
    /// before it with a scope that commits to the history. The highest state of
    /// the scopes of one item is the state after it. The state is open where a
    /// scope of that item can commit to several histories, and where a scope
    /// that is no timeline item stores no state or no current result, or has no
    /// known position. A history to which no scope with a position commits has its
    /// one state with faces.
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

    /// The history that `scope` binds. The scopes of one component that an item
    /// creates commit to one history, which any of them can bind.
    fn history_of(&self, stream: &str, scope: &DesignParameterScope) -> Option<&str> {
        let bound =
            |scope: &DesignParameterScope| self.scope_histories.get(&scope.id).map(String::as_str);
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

    /// The position of the timeline item to which `scope` belongs. A scope that
    /// is no item belongs to the item that links it. One that changes bodies and
    /// that no item links belongs to the item that creates its component.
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

    /// The planes of the end caps of `extrusion`, in the frame of its component:
    /// its new planes away from its start. There is none where the start is no
    /// plane of a sketch.
    fn caps(&self, extrusion: &Extrusion<'_>) -> Vec<AsmHistoricalPlane> {
        let Some(frame) = profile_frame(&extrusion.profile, self.sketches) else {
            return Vec::new();
        };
        let start = match extrusion.travel.start {
            TravelStart::ProfilePlane => frame.origin.get(),
            TravelStart::Offset(offset) => {
                frame.origin.get().translated(frame.normal.get(), offset)
            }
            TravelStart::Faces { .. } | TravelStart::Unread => return Vec::new(),
        };
        let Some(sweep) = frame.normal.get().unit() else {
            return Vec::new();
        };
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
            let state =
                extrude_selection_state(extrusion.scope, self.scope_histories, self.histories)?;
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
                (plane.normal.dot(sweep).abs() - 1.0).abs() <= self.angular_tolerance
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

    /// Whether one of `caps` lies at `offset` from the plane `target`, along its
    /// normal.
    fn ends_at(
        &self,
        caps: &[AsmHistoricalPlane],
        (origin, normal): (Point3, Vector3),
        offset: f64,
    ) -> bool {
        caps.iter().any(|cap| {
            let height = cap.origin.vector_from(origin).dot(normal);
            (cap.normal.dot(normal).abs() - 1.0).abs() <= self.angular_tolerance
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
        let along = outward.dot(sweep);
        if (along.abs() - 1.0).abs() > self.angular_tolerance {
            return None;
        }
        let has_cap = |height: f64| {
            caps.iter().any(|cap| {
                (cap.origin.vector_from(origin).dot(sweep) - height).abs() <= self.linear_tolerance
            })
        };
        let start = offset * along.signum();
        Some(has_cap(start) && has_cap(start + travel))
    }
}

/// Whether the state that `scope` stores holds a current result.
fn has_current_result(scope: &DesignParameterScope) -> bool {
    scope
        .tail_flags
        .is_none_or(|flags| !flags.no_result && !flags.rolled_back)
}

/// A point and the outward normal of the plane face `slot` of `topology`.
fn outward_plane(topology: &AsmHistoricalTopology, slot: i64) -> Option<(Point3, Vector3)> {
    let sample = topology
        .face_samples
        .iter()
        .find(|sample| sample.face == slot)?;
    let HistoricalFaceSurface::Plane(plane) = &sample.surface else {
        return None;
    };
    let sense = if sample.reversed { -1.0 } else { 1.0 };
    let normal = Vector3::from(*plane.frame().axis()).scale(sense);
    Some((plane.origin().get(), normal))
}

/// `point` and `normal`, moved by `placement`.
fn moved((point, normal): (Point3, Vector3), placement: Transform) -> Option<(Point3, Vector3)> {
    let point = placement.apply_point(point)?;
    let normal = placement.apply_normal(normal)?;
    Some((point.get(), *normal.as_raw()))
}

#[cfg(test)]
mod tests;
