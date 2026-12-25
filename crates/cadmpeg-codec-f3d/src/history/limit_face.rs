// SPDX-License-Identifier: Apache-2.0
//! Take the own face of an Extrude limit recipe in place of the face whose
//! boundary its nodes bind, where the stored states support the own face alone,
//! and charge a bound face that they do not support alone.

use super::body_closures::stable_ref;
use super::extrude_target::{changed_faces, exact_plane, Inputs};
use super::face_boundaries::face_changes_across_state_chain;
use super::face_operand_history::OwnNameFace;
use super::face_recipe::{own_name::named_faces, FaceRecipeIndex, MAX_FACE_RECIPE_MATCH_WORK};
use crate::design::extrude_travel::{TravelEnd, TravelSides, TravelStart};
use crate::design::extrusions::Extrusion;
use crate::design::sketches::Sketch;
use crate::history_records::{AsmHistoricalPlane, AsmHistoricalTopology};
use crate::loss::F3dLossCode;
use crate::records::feature::scope_layout::sole;
use crate::records::topology::face::DesignFaceOperand;
use cadmpeg_core::decode::WorkBudget;
use cadmpeg_ir::geometry::parallel;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::units::UnitVector3;
use std::collections::HashSet;

/// A plane by a point and the normal.
type Plane = (Point3, UnitVector3);

/// The stored offset of a limit does not settle the plane of the limit.
struct Unsettled;

/// Where the stored offset of a limit moves the plane of its face.
#[derive(Clone, Copy)]
enum Offset {
    /// The limit lies in the plane of the face.
    None,
    /// Along the outward normal of the face.
    Outward(f64),
    /// From the face of an end. It runs along the outward normal of a face
    /// parallel to the profile plane. For another face the records do not
    /// settle whether it runs along that normal or along the travel.
    End {
        distance: f64,
        profile_normal: Option<UnitVector3>,
        travel: Option<Vector3>,
    },
    /// The offset is not read.
    Unread,
}

/// A direction of an [`Offset::End`] from a face that is not parallel to the
/// profile plane.
#[derive(Clone, Copy)]
enum Along {
    Outward,
    Travel,
}

/// A face whose boundary the nodes of a limit recipe bind, and that an operand
/// keeps although the recipe names another face as its own.
pub(crate) struct BoundFace {
    operand: String,
    bound: i64,
    own: i64,
}

impl BoundFace {
    /// The losses of the faces of `held` that `operands` still select.
    pub(crate) fn charge(held: &[Self], operands: &[DesignFaceOperand]) -> Vec<LossNote> {
        held.iter()
            .filter(|face| {
                operands.iter().any(|operand| {
                    operand.id == face.operand && operand.resolved_face_slots == [face.bound]
                })
            })
            .map(|face| {
                F3dLossCode::FeatureExtrudeFaceRecipeBoundFaceAssumed.note(format!(
                    "Extrude face operand {} selects preceding face {}, whose complete boundary its recipe binds; the first prefix operand of the recipe names face {}, and the stored states do not support face {} alone (DR-335).",
                    face.operand, face.bound, face.own, face.bound
                ))
            })
            .collect()
    }
}

/// A limit of an extrusion.
struct Limit<'a> {
    group: &'a str,
    offset: Offset,
    /// For the end of the one side of an extrusion, the start point and the
    /// travel direction, where the records state both.
    travel: Option<(Point3, Vector3)>,
    start: bool,
}

/// The faces that the state change of an extrusion touches.
struct StateChange<'a> {
    before: &'a AsmHistoricalTopology,
    /// The faces that the transitions update or delete.
    changed: HashSet<i64>,
    /// The planes of the faces that the transitions insert or update.
    caps: Vec<Plane>,
    linear_tolerance: f64,
    angular_tolerance: f64,
}

impl StateChange<'_> {
    /// The plane at which `face` limits the extrusion, or `None` for a face
    /// without a plane and without an offset.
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

    /// Whether a stored cap lies in `plane`.
    fn has_cap(&self, plane: Plane) -> bool {
        self.caps
            .iter()
            .filter_map(|&cap| parallel::planes(plane, cap, self.angular_tolerance))
            .any(|(_, distance)| distance.abs() <= self.linear_tolerance)
    }

    /// Whether each direction that the offset of `limit` can have lets the
    /// states support `face` as its face and not support `other`.
    fn supports_alone(&self, limit: &Limit<'_>, face: i64, other: i64) -> bool {
        [Along::Outward, Along::Travel]
            .into_iter()
            .all(|along| self.supports_alone_along(limit, along, face, other))
    }

    fn supports_alone_along(&self, limit: &Limit<'_>, along: Along, face: i64, other: i64) -> bool {
        // The caps are planes, so they show nothing about a curved other face.
        let (Ok(Some(other_plane)), Ok(plane)) = (
            self.limit_plane(other, limit.offset, along),
            self.limit_plane(face, limit.offset, along),
        ) else {
            return false;
        };
        if self.changed.contains(&other) || self.has_cap(other_plane) {
            return false;
        }
        // Neither the cap at the start of an extrusion nor a side wall supports
        // its end. The travel goes to a parallel plane on either side of the
        // start plane, whatever its stored direction.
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

/// Select the own face of each limit recipe of `extrusions` whose nodes bind
/// another face, where the stored states support the own face alone. The
/// selection is charged with the other own faces. The result holds each bound
/// face that stays and that the states do not support alone. The caller charges
/// them after the last rule that can replace them.
pub(crate) fn bind(
    extrusions: &[Extrusion<'_>],
    sketches: &[Sketch],
    input: &mut Inputs<'_>,
) -> Vec<BoundFace> {
    let mut kept = Vec::new();
    for extrusion in extrusions {
        for limit in limits(extrusion, sketches) {
            bind_limit(extrusion, &limit, input, &mut kept);
        }
    }
    kept
}

/// The limits of `extrusion` that groups of faces state.
fn limits<'a>(extrusion: &'a Extrusion<'_>, sketches: &[Sketch]) -> Vec<Limit<'a>> {
    let travel = &extrusion.travel;
    let mut limits = Vec::new();
    if let TravelStart::Faces { group, offset } = &travel.start {
        limits.push(Limit {
            group,
            offset: if *offset == 0.0 {
                Offset::None
            } else {
                Offset::Outward(*offset)
            },
            travel: None,
            start: true,
        });
    }
    let frame = extrusion
        .profile
        .planar()
        .and_then(|planar| planar.sketch())
        .and_then(|id| sketches.iter().find(|sketch| sketch.id == *id))
        .map(|sketch| sketch.frame);
    let direction = frame
        .zip(travel.sign())
        .and_then(|(frame, sign)| frame.normal.get().scale(sign).unit());
    let start = frame.and_then(|frame| match travel.start {
        TravelStart::ProfilePlane => Some(frame.origin.get()),
        TravelStart::Offset(offset) => {
            Some(frame.origin.get().translated(frame.normal.get(), offset))
        }
        TravelStart::Faces { .. } | TravelStart::Unread => None,
    });
    let mut end = |end: &'a TravelEnd, sole: bool| {
        if let TravelEnd::Faces { group, offset } = end {
            limits.push(Limit {
                group,
                offset: match *offset {
                    None => Offset::Unread,
                    Some(0.0) => Offset::None,
                    Some(distance) => Offset::End {
                        distance,
                        profile_normal: frame
                            .and_then(|frame| UnitVector3::normalized(frame.normal.get())),
                        travel: direction.filter(|_| sole),
                    },
                },
                travel: start.zip(direction).filter(|_| sole),
                start: false,
            });
        }
    };
    match &travel.sides {
        TravelSides::One(only) => end(only, true),
        TravelSides::Two(first, second) => {
            end(first, false);
            end(second, false);
        }
        TravelSides::Symmetric(_) | TravelSides::Unread => {}
    }
    limits
}

fn bind_limit(
    extrusion: &Extrusion<'_>,
    limit: &Limit<'_>,
    input: &mut Inputs<'_>,
    kept: &mut Vec<BoundFace>,
) {
    let Some(group) = sole(input.groups.iter().filter(|group| group.id == limit.group)) else {
        return;
    };
    let stream = crate::ids::native_stream(&group.id);
    let is_member = |operand: &DesignFaceOperand| {
        operand.scope_record_index == group.scope_record_index
            && operand.group_record_index() == Some(group.record_index)
            && crate::ids::native_stream(&operand.id) == stream
            && operand.resolved_active_face.is_none()
            && operand.resolved_face_slots.len() == 1
            && names_several_faces(operand)
    };
    if !input.operands.iter().any(is_member) {
        return;
    }
    let Some(state) = super::face_selections::scope_selection_state(
        extrusion.scope,
        input.scope_histories,
        input.histories,
        |_, _| true,
    ) else {
        return;
    };
    let history = &input.histories[state.history];
    let current = &history.states()[state.state];
    let previous = &history.states()[state.previous];
    let Some(before) = history.topology(previous) else {
        return;
    };
    let states = face_changes_across_state_chain(history, current, previous.state_id)
        .zip(changed_faces(input.histories, history, current, previous))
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
    let mut recipes = None;
    for operand in input
        .operands
        .iter_mut()
        .filter(|operand| is_member(operand))
    {
        let [bound] = operand.resolved_face_slots[..] else {
            continue;
        };
        if named_faces(operand, &before).len() < 2 {
            continue;
        }
        let recipes = recipes.get_or_insert_with(|| FaceRecipeIndex::new(&before));
        let work = WorkBudget::new(MAX_FACE_RECIPE_MATCH_WORK);
        let binds = recipes.resolve(operand) == Some(bound)
            || recipes.resolve_boundary_program(operand, &work) == Ok(Some(bound));
        if !binds {
            continue;
        }
        let work = WorkBudget::new(MAX_FACE_RECIPE_MATCH_WORK);
        let Ok(Some(own)) = recipes.resolve_own_name(operand, &before, &work) else {
            continue;
        };
        if own == bound {
            continue;
        }
        let supports_alone = |face, other| {
            states
                .as_ref()
                .is_some_and(|states| states.supports_alone(limit, face, other))
        };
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
        OwnNameFace::settle(input.own_names, &operand.id);
        input.own_names.push(OwnNameFace {
            operand: operand.id.clone(),
            face: own,
        });
    }
}

/// Whether the references of `operand` name more than one face.
fn names_several_faces(operand: &DesignFaceOperand) -> bool {
    operand
        .recipe_references
        .iter()
        .flat_map(super::face_resolution::effective_faces)
        .filter_map(|face| stable_ref(face.as_str()))
        .collect::<HashSet<_>>()
        .len()
        > 1
}

#[cfg(test)]
mod tests;
