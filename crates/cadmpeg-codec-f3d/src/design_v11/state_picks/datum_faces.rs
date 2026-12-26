// SPDX-License-Identifier: Apache-2.0
//! The faces that a solved datum selects among those that its recipes
//! reference.

use std::collections::HashMap;

use cadmpeg_ir::design::anchored::AnchoredStates;
use cadmpeg_ir::design::construction::{
    kinds, AxisValue, Construction, ConstructionInput, ConstructionKind, InputReference,
    PlaneValue, Relation, ScalarDimension,
};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::ids::ParameterId;
use cadmpeg_ir::design::parameter::{DesignParameter, ParameterValue};
use cadmpeg_ir::design::refs::EntityRef;
use cadmpeg_ir::design::selection::{Members, PickTarget, Picks};
use cadmpeg_ir::geometry::{parallel, InlineSurface};
use cadmpeg_ir::ids::FaceId;
use cadmpeg_ir::math::portable::Portable;
use cadmpeg_ir::units::UnitVector3;
use cadmpeg_ir::Exactness;

use super::{integer_native_record, EntityKind, FeatureWalker, LiveState, Mark, MarkOwner};

pub(super) fn evaluated(parameters: &[DesignParameter]) -> HashMap<&ParameterId, f64> {
    parameters
        .iter()
        .filter_map(|parameter| match &parameter.value {
            Some(ParameterValue::Number(value)) => Some((&parameter.id, value.get())),
            _ => None,
        })
        .collect()
}

/// The direction of the solved `axis` whose one input is a face that it is
/// normal to.
pub(super) fn normal_axis(axis: &Construction<kinds::Axis>) -> Option<UnitVector3> {
    let [input] = axis.inputs.as_slice() else {
        return None;
    };
    let normal = input
        .role
        .as_ref()
        .is_some_and(|role| matches!(role.relation, Relation::Perpendicular));
    axis.resolved
        .as_ref()
        .filter(|_| normal)
        .map(|solved| solved.direction)
}

impl FeatureWalker<'_, '_> {
    /// Whether `resolved` is a plane face whose normal does not run along the
    /// solved axis that the face is normal to.
    pub(super) fn turns_from_datum(&self, resolved: &[EntityRef]) -> bool {
        let (Some(direction), [EntityRef::Face(face)]) = (self.datum_face_normal, resolved) else {
            return false;
        };
        let sine = self.angular_tolerance.portable_sin();
        self.states
            .topo
            .face_oriented_plane(face)
            .is_some_and(|(_, normal)| parallel::directions(direction, normal, sine).is_none())
    }

    pub(super) fn datum_recipe_faces(
        &self,
        stored: &[&LiveState],
        record: u32,
    ) -> Option<Vec<FaceId>> {
        let key = (self.stream, self.scope_record_index, record);
        let (EntityKind::Face, slots, _) = self.slots.resolve_datum(key)? else {
            return None;
        };
        let candidates = self.slots.datum_face_candidates.contains_key(&key);
        let mut faces = Vec::with_capacity(slots.len());
        for (slot, brep) in slots {
            let kind = EntityKind::Face;
            let source = self.brep_source.or(brep);
            let held = self
                .states
                .slot_entities(stored, self.prefix, source, kind, slot);
            if held == 0 && candidates {
                continue;
            }
            let EntityRef::Face(face) =
                self.states
                    .match_slot(stored, self.prefix, source, kind, slot)?
            else {
                return None;
            };
            if held != 1 {
                return None;
            }
            if !faces.contains(&face) {
                faces.push(face);
            }
        }
        Some(faces)
    }

    pub(super) fn settle_axis_faces(&mut self, axis: &mut Construction<kinds::Axis>) {
        if let Some(solved) = axis.resolved.clone() {
            self.settle_faces(axis, |walker, input, faces| {
                walker.axis_fits(&solved, input, faces)
            });
        }
    }

    pub(super) fn settle_plane_faces(&mut self, plane: &mut Construction<kinds::Plane>) {
        if let Some(solved) = plane.resolved.clone() {
            self.settle_faces(plane, |walker, input, faces| {
                walker.plane_fits(&solved, input, faces)
            });
        }
    }

    /// Whether the solved frame of `plane` lies midway between the two faces
    /// that its one input selects.
    pub(super) fn is_midway(&self, plane: &Construction<kinds::Plane>) -> bool {
        let (Some(solved), [input]) = (&plane.resolved, plane.inputs.as_slice()) else {
            return false;
        };
        let Some(InputReference::Picks(selection)) = &input.reference else {
            return false;
        };
        let Picks::Named(members) = &selection.picks else {
            return false;
        };
        let faces = members
            .as_slice()
            .iter()
            .map(|pick| match pick.resolved.as_deref() {
                Some([EntityRef::Face(face)]) => Some(face),
                _ => None,
            })
            .collect::<Option<Vec<_>>>();
        faces.is_some_and(|faces| faces.len() == 2 && self.plane_fits(solved, input, &faces))
    }

    fn settle_faces<K: ConstructionKind>(
        &mut self,
        construction: &mut Construction<K>,
        fits: impl Fn(&Self, &ConstructionInput, &[&FaceId]) -> bool,
    ) {
        for (index, input) in construction.inputs.iter_mut().enumerate() {
            let Some(chosen) = self.sole_fit(input, &fits) else {
                continue;
            };
            let Some(InputReference::Picks(selection)) = &mut input.reference else {
                continue;
            };
            let Picks::Named(members) = &mut selection.picks else {
                continue;
            };
            let mut picks = members.as_slice().to_vec();
            for (pick, face) in picks.iter_mut().zip(&chosen) {
                pick.resolved = Some(vec![EntityRef::Face(face.clone())]);
            }
            let Ok(rebuilt) = Members::new(picks) else {
                continue;
            };
            *members = rebuilt;
            self.changed = true;
            for pick in 0..chosen.len() {
                self.marks.push(Mark {
                    owner: MarkOwner::Feature(self.feature.clone()),
                    field: format!(
                        "value.element.value.inputs.{index}.reference.value.picks.value.{pick}.resolved"
                    ),
                    exactness: Exactness::Derived,
                });
            }
        }
    }

    fn sole_fit(
        &self,
        input: &ConstructionInput,
        fits: &impl Fn(&Self, &ConstructionInput, &[&FaceId]) -> bool,
    ) -> Option<Vec<FaceId>> {
        let Some(InputReference::Picks(selection)) = &input.reference else {
            return None;
        };
        let Picks::Named(members) = &selection.picks else {
            return None;
        };
        let stored = self.states.of_feature(self.feature).anchored(&selection.at);
        if stored.is_empty() {
            return None;
        }
        let referenced = members
            .as_slice()
            .iter()
            .map(|pick| {
                let native = pick.resolved.is_none()
                    && pick.context.is_none()
                    && pick.target == (PickTarget::Native { within: None });
                self.datum_recipe_faces(&stored, integer_native_record(pick).filter(|_| native)?)
            })
            .collect::<Option<Vec<_>>>()?;
        let choices: Vec<Vec<&FaceId>> = match referenced.as_slice() {
            [only] => only.iter().map(|face| vec![face]).collect(),
            [first, second] => first
                .iter()
                .flat_map(|first| second.iter().map(move |second| vec![first, second]))
                .collect(),
            _ => return None,
        };
        let mut fitting = choices.into_iter().filter(|faces| fits(self, input, faces));
        let chosen = fitting.next()?;
        fitting
            .next()
            .is_none()
            .then(|| chosen.into_iter().cloned().collect())
    }

    fn axis_fits(&self, axis: &AxisValue, input: &ConstructionInput, faces: &[&FaceId]) -> bool {
        let [face] = faces else {
            return false;
        };
        let sine = self.angular_tolerance.portable_sin();
        let line = (axis.origin.get(), axis.direction);
        match input.role.as_ref().map(|role| &role.relation) {
            Some(Relation::Perpendicular) => self
                .states
                .topo
                .face_oriented_plane(face)
                .and_then(|plane| parallel::planes(plane, line, sine))
                .is_some_and(|(_, distance)| distance.abs() <= self.linear_tolerance),
            Some(Relation::AxisOf) => {
                let (origin, frame) = match self.states.topo.face_surface(face) {
                    Some((InlineSurface::Cylinder(cylinder), _)) => {
                        (cylinder.origin(), *cylinder.frame())
                    }
                    Some((InlineSurface::Cone(cone), _)) => (cone.origin(), *cone.frame()),
                    _ => return false,
                };
                parallel::lines(line, (origin.get(), *frame.axis()), sine)
                    .is_some_and(|(_, distance)| distance <= self.linear_tolerance)
            }
            _ => false,
        }
    }

    fn plane_fits(&self, plane: &PlaneValue, input: &ConstructionInput, faces: &[&FaceId]) -> bool {
        let face = |face: &FaceId| self.states.topo.face_oriented_plane(face);
        match (input.role.as_ref().map(|role| &role.relation), faces) {
            (Some(Relation::Midway), [first, second]) => {
                let sine = self.angular_tolerance.portable_sin();
                let distance = |id: &FaceId| {
                    parallel::planes((plane.origin.get(), plane.normal), face(id)?, sine)
                        .map(|(_, distance)| distance)
                };
                distance(first)
                    .zip(distance(second))
                    .is_some_and(|(first, second)| {
                        first.abs() > self.linear_tolerance
                            && (first + second).abs() <= self.linear_tolerance
                    })
            }
            (Some(Relation::Angle), [only]) => {
                let value = match &input.value {
                    Some(ScalarDimension::Angle(Dimension::Parameter(id))) => {
                        self.parameters.get(id).copied()
                    }
                    Some(ScalarDimension::Angle(Dimension::Literal(angle))) => Some(angle.get()),
                    _ => None,
                };
                let Some((value, (_, face_normal))) = value.zip(face(only)) else {
                    return false;
                };
                let (normal, face_normal) = (plane.normal.as_raw(), *face_normal.as_raw());
                let expected = value.abs().rem_euclid(std::f64::consts::PI);
                let found = normal
                    .cross(face_normal)
                    .norm()
                    .portable_atan2(normal.dot(face_normal));
                (expected - found)
                    .abs()
                    .min((std::f64::consts::PI - expected - found).abs())
                    <= self.angular_tolerance
            }
            _ => false,
        }
    }
}
