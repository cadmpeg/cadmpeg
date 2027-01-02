// SPDX-License-Identifier: Apache-2.0
//! Take the own face of an Extrude limit recipe in place of the face whose
//! boundary its nodes bind, where the stored states support the own face alone,
//! and charge a bound face that they do not support alone.

use super::body_closures::stable_ref;
use super::extrude_target::{
    aligned, changed_faces, exact_plane, profile_frame, start_face_slot, sweep_with_start, Inputs,
};
use super::face_boundaries::face_changes_across_state_chain;
use super::face_operand_history::{FaceNames, OwnNameFace};
use super::face_recipe::{own_name::named_faces, FaceRecipeIndex, MAX_FACE_RECIPE_MATCH_WORK};
use crate::design::extrude_travel::{TravelEnd, TravelSides, TravelStart};
use crate::design::extrusions::Extrusion;
use crate::design::scope_members::OperandPlaces;
use crate::design::sketches::Sketch;
use crate::loss::F3dLossCode;
use cadmpeg_core::decode::{BudgetExhausted, WorkBudget};
use cadmpeg_core::CodecError;
use cadmpeg_f3d_native::history_records::fast_map::FastSet;
use cadmpeg_f3d_native::history_records::{AsmHistoricalPlane, AsmHistoricalTopology};
use cadmpeg_f3d_native::records::feature::scope_layout::sole;
use cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandGroup;
use cadmpeg_f3d_native::records::topology::face::DesignFaceOperand;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::topology::parallel;

type Plane = (Point3, cadmpeg_ir::scalar::UnitVector3);

struct Unsettled;

#[derive(Clone, Copy)]
enum Offset {
    None,
    Outward(f64),
    Unread,
}

pub(crate) struct BoundFace {
    operand: String,
    bound: i64,
    own: i64,
}

impl BoundFace {
    pub(crate) fn charge(held: &[Self], operands: &[DesignFaceOperand]) -> Vec<LossNote> {
        held.iter()
            .filter(|face| {
                operands.iter().any(|operand| {
                    operand.id == face.operand && operand.resolved_face_slots == [face.bound]
                })
            })
            .map(|face| bound_face_loss(&face.operand, face.bound, face.own))
            .collect()
    }
}

/// The loss of an operand that selects `bound`, the face whose complete
/// boundary its recipe binds, although the recipe names `own`.
pub(super) fn bound_face_loss(operand: &str, bound: i64, own: i64) -> LossNote {
    F3dLossCode::FeatureExtrudeFaceRecipeBoundFaceAssumed.note(format!(
        "Extrude face operand {operand} selects preceding face {bound}, whose complete boundary its recipe binds; the first prefix operand of the recipe names face {own}, and the stored states do not support face {bound} alone (DR-335)."
    ))
    .about(operand)
}

struct Limit {
    offset: Offset,
    travel: Option<(Point3, Vector3)>,
    start: bool,
}

struct StateChange<'a> {
    before: &'a AsmHistoricalTopology,
    changed: FastSet<i64>,
    caps: Vec<Plane>,
    linear_tolerance: f64,
    angular_tolerance: f64,
}

impl StateChange<'_> {
    fn limit_plane(&self, face: i64, offset: Offset) -> Result<Option<Plane>, Unsettled> {
        let plane = exact_plane(self.before, face).and_then(AsmHistoricalPlane::point_normal);
        let distance = match offset {
            Offset::None => return Ok(plane),
            Offset::Unread => return Err(Unsettled),
            Offset::Outward(distance) => distance,
        };
        let (origin, normal) = plane.ok_or(Unsettled)?;
        let direction = self
            .before
            .outward_normal(face)
            .and_then(Vector3::unit)
            .ok_or(Unsettled)?;
        Ok(Some((origin.translated(direction, distance), normal)))
    }

    fn has_cap(&self, plane: Plane) -> bool {
        self.caps
            .iter()
            .filter_map(|&cap| parallel::planes(plane, cap, self.angular_tolerance))
            .any(|(_, distance)| distance.abs() <= self.linear_tolerance)
    }

    fn supports_alone(&self, limit: &Limit, face: i64, other: i64) -> bool {
        let (Ok(Some(other_plane)), Ok(plane)) = (
            self.limit_plane(other, limit.offset),
            self.limit_plane(face, limit.offset),
        ) else {
            return false;
        };
        if self.changed.contains(&other) || self.has_cap(other_plane) {
            return false;
        }
        let off_start = |(origin, normal): Plane| {
            limit.start
                || limit.travel.is_some_and(|(start, direction)| {
                    aligned(*normal.as_raw(), direction, self.angular_tolerance)
                        && origin.vector_from(start).dot(direction).abs() > self.linear_tolerance
                })
        };
        self.changed.contains(&face)
            || plane.is_some_and(|plane| off_start(plane) && self.has_cap(plane))
    }
}

pub(crate) fn bind(
    extrusions: &[Extrusion<'_>],
    sketches: &[Sketch],
    input: &mut Inputs<'_>,
    losses: &mut Vec<LossNote>,
) -> Result<Vec<BoundFace>, CodecError> {
    let mut places = None;
    let mut kept = Vec::new();
    for extrusion in extrusions {
        let travel = &extrusion.travel;
        let mut raw = Vec::new();
        if let TravelStart::Faces { group, offset } = &travel.start {
            raw.push((group.as_str(), true, Some(*offset), false));
        }
        let ends: &[(&TravelEnd, bool)] = match &travel.sides {
            TravelSides::One(only) => &[(only, true)],
            TravelSides::Two(first, second) => &[(first, false), (second, false)],
            TravelSides::Symmetric(_) | TravelSides::Unread => &[],
        };
        for &(end, is_sole) in ends {
            if let TravelEnd::Faces { group, offset } = end {
                raw.push((group.as_str(), false, *offset, is_sole));
            }
        }
        let qualifying: Vec<_> = raw
            .into_iter()
            .filter_map(|(id, start, offset, is_sole)| {
                let group = sole(input.groups.iter().filter(|group| group.id == id))?;
                let operands = places
                    .get_or_insert_with(|| OperandPlaces::of(input.operands))
                    .list(input.operands);
                let held = group.members().iter().any(|member| {
                    operands
                        .at(group, member.value)
                        .any(|operand| is_member(operand, group))
                });
                held.then_some((group, start, offset, is_sole))
            })
            .collect();
        let Some(places) = places.as_ref().filter(|_| !qualifying.is_empty()) else {
            continue;
        };
        let Some(state) = super::face_selections::scope_selection_state(
            extrusion.scope,
            input.scope_histories.of(&extrusion.scope.id),
            input.histories,
            |_, _| true,
        ) else {
            continue;
        };
        let history = &input.histories[state.history];
        let current = &history.states()[state.state];
        let previous = &history.states()[state.previous];
        let Some(before) = history.topology(previous) else {
            continue;
        };
        let states = face_changes_across_state_chain(history, current, previous.state_id)
            .zip(changed_faces(history, current, previous))
            .zip(history.topology(current))
            .map(|((changed, touched), after)| StateChange {
                before: &before,
                changed,
                caps: touched
                    .into_iter()
                    .filter_map(|face| exact_plane(&after, face)?.point_normal())
                    .collect(),
                linear_tolerance: input.linear_tolerance,
                angular_tolerance: input.angular_tolerance,
            });
        let sweep = if qualifying.iter().any(|&(_, start, _, _)| !start) {
            let frame = profile_frame(&extrusion.profile, sketches);
            let start_face = start_face_slot(
                travel,
                extrusion.scope,
                input.groups,
                &places.list(input.operands),
                current,
            )?;
            frame.and_then(|frame| {
                sweep_with_start(travel, &frame, &before, start_face, input.angular_tolerance)
            })
        } else {
            None
        };
        for (group, start, offset, is_sole) in qualifying {
            let limit = Limit {
                offset: match offset {
                    Some(0.0) => Offset::None,
                    Some(distance) => Offset::Outward(distance),
                    None => Offset::Unread,
                },
                travel: sweep
                    .and_then(|(direction, origin)| Some((origin?, direction)))
                    .filter(|_| !start && is_sole),
                start,
            };
            let shared_state = input
                .state_indexes
                .map(|store| store.get(history, previous));
            bind_limit(
                group,
                &limit,
                &before,
                states.as_ref(),
                shared_state.as_deref(),
                input.operands,
                (input.own_names, &mut kept, losses),
            );
        }
    }
    Ok(kept)
}

fn is_member(operand: &DesignFaceOperand, group: &DesignConstructionOperandGroup) -> bool {
    super::extrude_target::in_group(operand, group)
        && operand.resolved_active_face.is_none()
        && operand.resolved_face_slots.len() == 1
        && names_several_faces(operand)
}

fn bind_limit(
    group: &DesignConstructionOperandGroup,
    limit: &Limit,
    before: &AsmHistoricalTopology,
    states: Option<&StateChange<'_>>,
    shared_state: Option<&super::state_index::StateIndex>,
    operands: &mut [DesignFaceOperand],
    (own_names, kept, losses): (
        &mut Vec<OwnNameFace>,
        &mut Vec<BoundFace>,
        &mut Vec<LossNote>,
    ),
) {
    let mut recipes = None;
    for operand in operands
        .iter_mut()
        .filter(|operand| is_member(operand, group))
    {
        let [bound] = operand.resolved_face_slots[..] else {
            continue;
        };
        if named_faces(operand, before).len() < 2 {
            continue;
        }
        let recipes = match shared_state {
            Some(shared) => shared.face_recipes(before),
            None => recipes.get_or_insert_with(|| FaceRecipeIndex::new(before)),
        };
        let binds = if recipes.resolve(operand) == Some(bound) {
            true
        } else {
            let work = WorkBudget::new(MAX_FACE_RECIPE_MATCH_WORK);
            match recipes.resolve_boundary_program(operand, &work) {
                Ok(Some(face)) => face == bound,
                Ok(None) => false,
                Err(BudgetExhausted) => {
                    losses.push(super::deleted_named_face::work_exceeded(operand));
                    false
                }
            }
        };
        if !binds {
            continue;
        }
        let work = WorkBudget::new(MAX_FACE_RECIPE_MATCH_WORK);
        let own = match recipes.resolve_own_name(operand, before, &work) {
            Ok(Some(own)) => own,
            Ok(None) => continue,
            Err(BudgetExhausted) => {
                losses.push(super::deleted_named_face::work_exceeded(operand));
                continue;
            }
        };
        if own == bound {
            continue;
        }
        let supports_alone =
            |face, other| states.is_some_and(|states| states.supports_alone(limit, face, other));
        if !supports_alone(own, bound) {
            if !supports_alone(bound, own) {
                kept.push(BoundFace {
                    operand: operand.id.clone(),
                    bound,
                    own,
                });
            }
            continue;
        }
        operand.resolved_face_slots = vec![own];
        OwnNameFace::settle(own_names, &operand.id);
        own_names.push(OwnNameFace {
            operand: operand.id.clone(),
            face: own,
            names: FaceNames::FirstOperand,
        });
    }
}

fn names_several_faces(operand: &DesignFaceOperand) -> bool {
    operand
        .recipe_references
        .iter()
        .flat_map(crate::design::face_resolve::effective_faces)
        .filter_map(|face| stable_ref(face.as_str()))
        .collect::<FastSet<_>>()
        .len()
        > 1
}

#[cfg(test)]
mod tests;
