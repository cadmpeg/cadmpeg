// SPDX-License-Identifier: Apache-2.0
//! The reason of each Extrude profile that stays a native pick and that no
//! other loss gives.

use super::sketch_profiles::composable_sketch_profiles;
use crate::design::extrusions::Extrusion;
use crate::design::profiles::{PlanarProfileRef, ProfileRef};
use crate::history::face_resolution::effective_faces;
use crate::ids::native_stream;
use crate::loss::F3dLossCode;
use crate::records::feature::scope::DesignParameterScope;
use crate::records::sketch_placement::DesignSketchPlacement;
use crate::records::topology::construction::DesignConstructionOperandGroup;
use crate::records::topology::entity_selection::{
    DesignEntitySelectionOperand, DesignProfileCurveSelection,
};
use crate::records::topology::extrude_selection::DesignExtrudeOperandRole;
use crate::records::topology::face::DesignFaceOperand;
use crate::records::topology::sketch_profile::DesignSketchProfileOperand;
use cadmpeg_ir::report::loss::LossNote;

/// The losses that give the reason of a native profile.
const REASONS: [F3dLossCode; 7] = [
    F3dLossCode::FeatureProfileRegionUnresolved,
    F3dLossCode::FeatureExtrudeProfileSketchAbsent,
    F3dLossCode::FeatureExtrudeProfileGroupNative,
    F3dLossCode::FeatureExtrudeProfileFaceSetDisputed,
    F3dLossCode::FeatureExtrudeProfileFaceSearchCapped,
    F3dLossCode::FeatureExtrudeProfileFaceCurved,
    F3dLossCode::FeatureExtrudeSketchTextSkipped,
];

/// The records that the members of a profile group name.
pub(crate) struct MemberRecords<'a> {
    pub(crate) groups: &'a [DesignConstructionOperandGroup],
    pub(crate) faces: &'a [DesignFaceOperand],
    pub(crate) curves: &'a [DesignProfileCurveSelection],
    pub(crate) entities: &'a [DesignEntitySelectionOperand],
    pub(crate) placements: &'a [DesignSketchPlacement],
}

/// The members of the profile groups of one Extrude, by what they select.
#[derive(Debug, Default, PartialEq)]
struct Members {
    /// Members that select a face.
    faces: Vec<u32>,
    /// Members whose face names occur on no preceding face.
    absent: Vec<u32>,
    /// Members whose face names occur there and select no one face.
    open: Vec<u32>,
    /// Members that select Sketch curves.
    curves: Vec<u32>,
    /// Members that select entities of another kind.
    entities: Vec<u32>,
    /// Members of a record form that no reader takes.
    unread: Vec<u32>,
}

/// Give each Extrude whose profile is a native pick a loss with its feature
/// and the reason. A loss of `losses` that gives the reason of its profile
/// group takes the feature. Without such a loss,
/// `feature.profile-region-unresolved` gives the reason.
pub(crate) fn charge_native_profiles(
    extrusions: &[Extrusion<'_>],
    records: &MemberRecords<'_>,
    losses: &mut Vec<LossNote>,
) {
    let mut unstated = Vec::new();
    let mut reasons = losses
        .iter_mut()
        .filter(|loss| REASONS.iter().any(|code| loss.code == code.kind()))
        .collect::<Vec<_>>();
    for extrusion in extrusions {
        let ProfileRef::Planar(PlanarProfileRef::Native(native)) = &extrusion.profile else {
            continue;
        };
        let Some(stream) = native_stream(&extrusion.scope.id) else {
            continue;
        };
        let owner = format!("Feature {}", extrusion.feature);
        // The group of a surface Extrude has another role.
        let groups = records.groups_of(extrusion.scope, stream, |group| {
            group.extrude_role() == Some(DesignExtrudeOperandRole::Profile) || group.id == *native
        });
        let mut stated = false;
        for loss in &mut reasons {
            if names(&loss.message, &owner) {
                stated = true;
            } else if groups.iter().any(|group| {
                names(
                    &loss.message,
                    &format!("Extrude profile group {}", group.id),
                )
            }) {
                loss.message = format!("{owner}: {}", loss.message);
                stated = true;
            }
        }
        if stated {
            continue;
        }
        let reason = if let Some(operand) = extrusion.scope.extrude_profile() {
            records.unplaced_sketch(stream, operand).unwrap_or_else(|| {
                format!(
                    "the selection of its operand in the Sketch {} gives no profile",
                    operand.entity_id.as_str()
                )
            })
        } else if let Some(operands) = extrusion.scope.extrude_native_profiles() {
            operands
                .first()
                .filter(|_| composable_sketch_profiles(operands))
                .and_then(|operand| records.unplaced_sketch(stream, operand))
                .unwrap_or_else(|| {
                    format!(
                        "the regions of its {} Sketch-profile operands do not resolve to one selection",
                        operands.len()
                    )
                })
        } else {
            members(extrusion.scope, stream, &groups, records).reason()
        };
        unstated.push(F3dLossCode::FeatureProfileRegionUnresolved.note(format!(
            "{owner} keeps its profile as a native pick: {reason}."
        )));
    }
    losses.extend(unstated);
}

/// Whether `message` holds the name `owner` in full.
fn names(message: &str, owner: &str) -> bool {
    message
        .split_once(owner)
        .is_some_and(|(_, rest)| !rest.starts_with(|next: char| next.is_ascii_alphanumeric()))
}

impl<'a> MemberRecords<'a> {
    /// The groups of `scope` in `stream` that `is_profile` takes.
    fn groups_of(
        &self,
        scope: &DesignParameterScope,
        stream: &str,
        is_profile: impl Fn(&DesignConstructionOperandGroup) -> bool,
    ) -> Vec<&'a DesignConstructionOperandGroup> {
        self.groups
            .iter()
            .filter(|group| {
                group.scope_record_index == scope.record_index
                    && is_profile(group)
                    && native_stream(&group.id) == Some(stream)
            })
            .collect()
    }

    /// The reason of `operand` where its Sketch has no placement in `stream`.
    fn unplaced_sketch(
        &self,
        stream: &str,
        operand: &DesignSketchProfileOperand,
    ) -> Option<String> {
        let placed = self.placements.iter().any(|placement| {
            native_stream(&placement.id) == Some(stream) && placement.entity_id == operand.entity_id
        });
        (!placed).then(|| {
            format!(
                "the Sketch {} that its operand names has no placement",
                operand.entity_id.as_str()
            )
        })
    }
}

/// The members of the profile groups `groups` of `scope`.
fn members(
    scope: &DesignParameterScope,
    stream: &str,
    groups: &[&DesignConstructionOperandGroup],
    records: &MemberRecords<'_>,
) -> Members {
    let of_scope =
        |id: &str, owner: u32| owner == scope.record_index && native_stream(id) == Some(stream);
    let mut members = Members::default();
    for record in groups
        .iter()
        .flat_map(|group| group.members())
        .map(|member| member.value)
        .filter(|record| !groups.iter().any(|group| group.record_index == *record))
    {
        let face = records.faces.iter().find(|operand| {
            operand.record_index() == record && of_scope(&operand.id, operand.scope_record_index)
        });
        let curve = || {
            records.curves.iter().any(|selection| {
                selection.record_index == record
                    && of_scope(&selection.id, selection.scope_record_index)
            })
        };
        let entity = || {
            records.entities.iter().any(|operand| {
                operand.record_index() == record
                    && of_scope(&operand.id, operand.scope_record_index)
            })
        };
        let kind = match face {
            Some(face)
                if !face.resolved_face_slots.is_empty() || face.resolved_active_face.is_some() =>
            {
                &mut members.faces
            }
            Some(face) if names_a_face(face) => &mut members.open,
            Some(_) => &mut members.absent,
            None if curve() => &mut members.curves,
            None if entity() => &mut members.entities,
            None => &mut members.unread,
        };
        kind.push(record);
    }
    members
}

/// Whether a name of the recipe of `operand` occurs on a preceding face.
fn names_a_face(operand: &DesignFaceOperand) -> bool {
    operand
        .recipe_references
        .iter()
        .any(|reference| !effective_faces(reference).is_empty())
}

impl Members {
    fn reason(&self) -> String {
        let causes = [
            (
                &self.unread,
                "no profile is read from the selections of its members",
                "",
            ),
            (
                &self.entities,
                "its members",
                " select entities that form no profile",
            ),
            (
                &self.curves,
                "its members",
                " select Sketch curves that form no one selection",
            ),
            (
                &self.absent,
                "no preceding face is found with a name that the recipes of its members",
                " store",
            ),
            (
                &self.open,
                "the recipes of its members",
                " name preceding faces and select no one face",
            ),
        ]
        .into_iter()
        .filter(|(members, ..)| !members.is_empty())
        .map(|(members, before, after)| format!("{before} {members:?}{after}"))
        .collect::<Vec<_>>();
        if !causes.is_empty() {
            causes.join(", and ")
        } else if self.faces.is_empty() {
            "its profile group has no members".to_owned()
        } else {
            format!(
                "its members {:?} each select a face, and these faces form no one profile",
                self.faces
            )
        }
    }
}

#[cfg(test)]
mod tests;
