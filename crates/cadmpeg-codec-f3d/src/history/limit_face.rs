// SPDX-License-Identifier: Apache-2.0
//! Take the own face of an Extrude limit recipe in place of the face whose
//! boundary its nodes bind, where the stored states support the own face alone,
//! and charge a bound face that they do not support alone.

use super::body_closures::stable_ref;
use super::extrude_target::{
    changed_faces, exact_plane, profile_frame, start_face_slot, sweep_with_start, Inputs,
};
use super::face_boundaries::face_changes_across_state_chain;
use super::face_operand_history::{FaceNames, OwnNameFace};
use super::face_recipe::{own_name::named_faces, FaceRecipeIndex, MAX_FACE_RECIPE_MATCH_WORK};
use crate::design::extrude_travel::{TravelEnd, TravelSides, TravelStart};
use crate::design::extrusions::Extrusion;
use crate::design::scope_members::OperandPlaces;
use crate::design::sketches::Sketch;
use crate::loss::F3dLossCode;
use cadmpeg_core::decode::WorkBudget;
use cadmpeg_core::CodecError;
use cadmpeg_f3d_native::history_records::fast_map::FastSet;
use cadmpeg_f3d_native::history_records::{AsmHistoricalPlane, AsmHistoricalTopology};
use cadmpeg_f3d_native::records::feature::scope_layout::sole;
use cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandGroup;
use cadmpeg_f3d_native::records::topology::face::DesignFaceOperand;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::UnitVector3;
use cadmpeg_ir::topology::parallel;

type Plane = (Point3, UnitVector3);

struct Unsettled;

#[derive(Clone, Copy)]
enum Offset {
    None,
    Outward(f64),
    End {
        distance: f64,
        profile_normal: Option<UnitVector3>,
        travel: Option<Vector3>,
    },
    Unread,
}

#[derive(Clone, Copy)]
enum Along {
    Outward,
    Travel,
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
    fn limit_plane(
        &self,
        face: i64,
        offset: Offset,
        along: Along,
    ) -> Result<Option<Plane>, Unsettled> {
        let plane = exact_plane(self.before, face).and_then(AsmHistoricalPlane::point_normal);
        if matches!(offset, Offset::None) {
            return Ok(plane);
        }
        let (origin, normal) = plane.ok_or(Unsettled)?;
        let outward = || self.before.outward_normal(face).and_then(Vector3::unit);
        let (direction, distance) = match offset {
            Offset::None | Offset::Unread => return Err(Unsettled),
            Offset::Outward(distance) => (outward(), distance),
            Offset::End {
                distance,
                profile_normal,
                travel,
            } => {
                let parallel = profile_normal.is_some_and(|profile| {
                    parallel::directions(profile, normal, self.angular_tolerance).is_some()
                });
                let direction = match along {
                    Along::Travel if !parallel => travel,
                    Along::Outward | Along::Travel => outward(),
                };
                (direction, distance)
            }
        };
        let direction = direction.ok_or(Unsettled)?;
        Ok(Some((origin.translated(direction, distance), normal)))
    }

    fn has_cap(&self, plane: Plane) -> bool {
        self.caps
            .iter()
            .filter_map(|&cap| parallel::planes(plane, cap, self.angular_tolerance))
            .any(|(_, distance)| distance.abs() <= self.linear_tolerance)
    }

    fn supports_alone(&self, limit: &Limit, face: i64, other: i64) -> bool {
        [Along::Outward, Along::Travel]
            .into_iter()
            .all(|along| self.supports_alone_along(limit, along, face, other))
    }

    fn supports_alone_along(&self, limit: &Limit, along: Along, face: i64, other: i64) -> bool {
        let (Ok(Some(other_plane)), Ok(plane)) = (
            self.limit_plane(other, limit.offset, along),
            self.limit_plane(face, limit.offset, along),
        ) else {
            return false;
        };
        if self.changed.contains(&other) || self.has_cap(other_plane) {
            return false;
        }
        let off_start = |(origin, normal): Plane| {
            limit.start
                || limit.travel.is_some_and(|(start, direction)| {
                    (normal.as_raw().dot(direction).abs() - 1.0).abs() <= self.angular_tolerance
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
                let stream = cadmpeg_f3d_native::ids::native_stream(&group.id);
                let operands = places
                    .get_or_insert_with(|| OperandPlaces::of(input.operands))
                    .list(input.operands);
                let held = group.members().iter().any(|member| {
                    operands
                        .at(group, member.value)
                        .any(|operand| is_member(operand, group, stream))
                });
                held.then_some((group, start, offset, is_sole))
            })
            .collect();
        let Some(places) = places.as_ref().filter(|_| !qualifying.is_empty()) else {
            continue;
        };
        let Some(state) = super::face_selections::scope_selection_state(
            extrusion.scope,
            input.scope_histories,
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
        let (frame, sweep) = if qualifying.iter().any(|&(_, start, _, _)| !start) {
            let frame = profile_frame(&extrusion.profile, sketches);
            let start_face = start_face_slot(
                travel,
                extrusion.scope,
                input.groups,
                &places.list(input.operands),
                current,
            )?;
            let sweep = frame.and_then(|frame| {
                sweep_with_start(travel, &frame, &before, start_face, input.angular_tolerance)
            });
            (frame, sweep)
        } else {
            (None, None)
        };
        for (group, start, offset, is_sole) in qualifying {
            let limit = Limit {
                offset: match (start, offset) {
                    (_, Some(0.0)) => Offset::None,
                    (true, Some(distance)) => Offset::Outward(distance),
                    (_, None) => Offset::Unread,
                    (false, Some(distance)) => Offset::End {
                        distance,
                        profile_normal: frame
                            .and_then(|frame| UnitVector3::normalized(frame.normal.get())),
                        travel: sweep.map(|(direction, _)| direction).filter(|_| is_sole),
                    },
                },
                travel: sweep
                    .and_then(|(direction, origin)| Some((origin?, direction)))
                    .filter(|_| !start && is_sole),
                start,
            };
            bind_limit(
                group,
                &limit,
                &before,
                states.as_ref(),
                input.operands,
                input.own_names,
                &mut kept,
            );
        }
    }
    Ok(kept)
}

fn is_member(
    operand: &DesignFaceOperand,
    group: &DesignConstructionOperandGroup,
    stream: Option<&str>,
) -> bool {
    operand.scope_record_index == group.scope_record_index
        && operand.group_record_index() == Some(group.record_index)
        && cadmpeg_f3d_native::ids::native_stream(&operand.id) == stream
        && operand.resolved_active_face.is_none()
        && operand.resolved_face_slots.len() == 1
        && names_several_faces(operand)
}

fn bind_limit(
    group: &DesignConstructionOperandGroup,
    limit: &Limit,
    before: &AsmHistoricalTopology,
    states: Option<&StateChange<'_>>,
    operands: &mut [DesignFaceOperand],
    own_names: &mut Vec<OwnNameFace>,
    kept: &mut Vec<BoundFace>,
) {
    let stream = cadmpeg_f3d_native::ids::native_stream(&group.id);
    let mut recipes = None;
    for operand in operands
        .iter_mut()
        .filter(|operand| is_member(operand, group, stream))
    {
        let [bound] = operand.resolved_face_slots[..] else {
            continue;
        };
        if named_faces(operand, before).len() < 2 {
            continue;
        }
        let recipes = recipes.get_or_insert_with(|| FaceRecipeIndex::new(before));
        let work = WorkBudget::new(MAX_FACE_RECIPE_MATCH_WORK);
        let binds = recipes.resolve(operand) == Some(bound)
            || recipes.resolve_boundary_program(operand, &work) == Ok(Some(bound));
        if !binds {
            continue;
        }
        let work = WorkBudget::new(MAX_FACE_RECIPE_MATCH_WORK);
        let Ok(Some(own)) = recipes.resolve_own_name(operand, before, &work) else {
            continue;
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
