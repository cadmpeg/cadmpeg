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
use crate::history::face_recipe::own_name::{faces_with_full_name, named_faces};
use crate::history::face_recipe::{FaceRecipeIndex, MAX_FACE_RECIPE_MATCH_WORK};
use crate::history::face_resolution::effective_faces;
use crate::history::face_selections::extrude_selection_state;
use crate::history::recipe_index::RecipeTopologyCache;
use cadmpeg_f3d_native::history_records::states::unique_history_state;
use cadmpeg_f3d_native::history_records::{
    AsmDeltaState, AsmHistoricalPlane, AsmHistoricalTopology, AsmHistory, HistoricalFaceSurface,
};
use cadmpeg_f3d_native::ids::{document_prefix, native_stream};
use cadmpeg_f3d_native::records::entity_header::DesignFeatureTimeline;
use cadmpeg_f3d_native::records::feature::component_item::can_change_bodies;
use cadmpeg_f3d_native::records::feature::extrude::limit_face::DesignExtrudeLimitFace;
use cadmpeg_f3d_native::records::feature::scope::{DesignParameterScope, DesignScopePayloadMut};
use cadmpeg_f3d_native::records::recipes::DesignComponentNamingSpace;
use cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandGroup;
use cadmpeg_f3d_native::records::topology::face::DesignFaceOperand;

pub(crate) struct Inputs<'a> {
    pub(crate) sketches: &'a [Sketch],
    pub(crate) groups: &'a [DesignConstructionOperandGroup],
    pub(crate) places: &'a HashMap<String, LimitPlaces>,
    pub(crate) withdrawn: &'a Withdrawn,
    pub(crate) naming_spaces: &'a [DesignComponentNamingSpace],
    pub(crate) scopes: &'a [DesignParameterScope],
    pub(crate) timelines: &'a [DesignFeatureTimeline],
    pub(crate) histories: &'a [AsmHistory],
    pub(crate) scope_histories: &'a HashMap<String, String>,
    pub(crate) linear_tolerance: f64,
    pub(crate) angular_tolerance: f64,
}

pub(crate) type LimitFaces = Vec<(String, DesignExtrudeLimitFace)>;

pub(crate) type Withdrawn = HashMap<String, i64>;

pub(crate) fn is_elsewhere(group: &str, places: &HashMap<String, LimitPlaces>) -> bool {
    places.get(group).is_some_and(LimitPlaces::same_component)
}

pub(crate) fn withdraw(
    operands: &mut [DesignFaceOperand],
    groups: &[DesignConstructionOperandGroup],
    places: &HashMap<String, LimitPlaces>,
) -> Withdrawn {
    let mut withdrawn = Withdrawn::new();
    for group in groups
        .iter()
        .filter(|group| is_elsewhere(&group.id, places))
    {
        for operand in operands
            .iter_mut()
            .filter(|operand| selects_for(operand, group))
        {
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

fn clear(operand: &mut DesignFaceOperand) {
    operand.resolved_face_slots.clear();
    operand.resolved_active_face = None;
}

fn selects_for(operand: &DesignFaceOperand, group: &DesignConstructionOperandGroup) -> bool {
    operand.scope_record_index == group.scope_record_index
        && operand.group_record_index() == Some(group.record_index)
        && native_stream(&operand.id) == native_stream(&group.id)
}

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
        for end in ends.into_iter().flatten() {
            let TravelEnd::Faces { group, offset } = end else {
                continue;
            };
            let (Some(places), Some(group)) = (
                inputs.places.get(group),
                sole(inputs.groups.iter().filter(|held| held.id == *group)),
            ) else {
                continue;
            };
            let members = operands
                .iter_mut()
                .filter(|operand| selects_for(operand, group));
            let Some(operand) = sole(members) else {
                continue;
            };
            let face = inputs.face(extrusion, (group, places, *offset), operand, &ordinals)?;
            if face.is_some() || places.same_component() {
                clear(operand);
            }
            if let Some(face) = face {
                found.push((extrusion.scope.id.clone(), face));
            }
        }
    }
    Ok(found)
}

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
    fn face(
        &self,
        extrusion: &Extrusion<'_>,
        (group, places, offset): (&DesignConstructionOperandGroup, &LimitPlaces, Option<f64>),
        operand: &DesignFaceOperand,
        ordinals: &ScopeOrder<'_>,
    ) -> Result<Option<DesignExtrudeLimitFace>, CodecError> {
        let names_own_face = operand
            .recipe_references
            .iter()
            .any(|reference| !effective_faces(reference).is_empty());
        if names_own_face && !places.same_component() {
            return Ok(None);
        }
        if places.same_component() {
            let withdrawn = self.withdrawn.get(&operand.id).copied();
            let state =
                extrude_selection_state(extrusion.scope, self.scope_histories, self.histories);
            if let Some(state) = state {
                let history = &self.histories[state.history];
                let entered = (history, &history.states()[state.previous]);
                let limit = (group, places, offset);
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
                self.face_in(entered, extrusion, (group, places, offset), (operand, None))
            }
            None => Ok(None),
        }
    }

    fn face_in(
        &self,
        (history, state): (&AsmHistory, &AsmDeltaState),
        extrusion: &Extrusion<'_>,
        (group, places, offset): (&DesignConstructionOperandGroup, &LimitPlaces, Option<f64>),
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
        let caps = self.caps(extrusion);
        // The names stand in front of the nodes, so they read where the nodes
        // do not.
        let fully_named = if named.is_empty() && !places.same_component() {
            let work = WorkBudget::new(MAX_FACE_RECIPE_MATCH_WORK);
            faces_with_full_name(&named_operand, &topology, &work).unwrap_or_default()
        } else {
            BTreeSet::new()
        };
        let candidates = if named.is_empty() {
            fully_named.iter().copied().chain(withdrawn).collect()
        } else {
            named.clone()
        };
        let agrees = |slot| {
            let (placement, offset) = (placement?, offset?);
            let plane = exact_plane(&topology, slot)?;
            let normal = if offset == 0.0 {
                plane.normal
            } else {
                outward_plane(&topology, slot)?.1
            };
            let target = moved((plane.origin, normal), placement)?;
            Some(self.ends_at(&caps, target, offset))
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
                recipes()
                    .resolve_own_name(&named_operand, &topology, &work)
                    .ok()?
            })
            .or_else(|| {
                let work = WorkBudget::new(MAX_FACE_RECIPE_MATCH_WORK);
                let equal = if agreeing.is_empty() {
                    &named
                } else {
                    &agreeing
                };
                let mut closest = recipes()
                    .closest_named_faces(&named_operand, equal, &work)
                    .ok()?;
                if closest.is_empty() {
                    closest.extend(&agreeing);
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
                    let holds = other
                        .tail_flags
                        .is_none_or(|flags| !flags.no_result && !flags.rolled_back);
                    (commits && (is_item || holds)).then_some(id)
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
        let state_id = last?.1?;
        sole(
            history
                .states()
                .iter()
                .filter(|state| state.state_id == state_id),
        )
    }

    fn in_stream<'s>(&'s self, stream: &'s str) -> impl Iterator<Item = &'s DesignParameterScope> {
        self.scopes
            .iter()
            .filter(move |scope| native_stream(&scope.id) == Some(stream))
    }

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

    fn caps(&self, extrusion: &Extrusion<'_>) -> Vec<AsmHistoricalPlane> {
        let read = || -> Option<Vec<AsmHistoricalPlane>> {
            let frame = profile_frame(&extrusion.profile, self.sketches)?;
            let normal = frame.normal.get();
            let sweep = normal.unit()?;
            let start = frame
                .origin
                .get()
                .translated(normal, extrusion.travel.start_height()?);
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
            let tolerances = (self.linear_tolerance, self.angular_tolerance);
            let caps = changed_faces(history, current, previous)?
                .into_iter()
                .filter_map(|slot| exact_plane(&after, slot))
                .filter(|cap| crosses_travel(cap, start, sweep, tolerances))
                .filter(|cap| {
                    !earlier.iter().any(|plane| {
                        (plane.normal.dot(sweep).abs() - 1.0).abs() <= self.angular_tolerance
                            && plane.origin.vector_from(cap.origin).dot(sweep).abs()
                                <= self.linear_tolerance
                    })
                })
                .cloned()
                .collect();
            Some(caps)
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
            (cap.normal.dot(normal).abs() - 1.0).abs() <= self.angular_tolerance
                && (height - offset).abs() <= self.linear_tolerance
        })
    }
}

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

fn moved((point, normal): (Point3, Vector3), placement: Transform) -> Option<(Point3, Vector3)> {
    let point = placement.apply_point(point)?;
    let normal = placement.apply_normal(normal)?;
    Some((point.get(), *normal.as_raw()))
}

#[cfg(test)]
mod tests;
