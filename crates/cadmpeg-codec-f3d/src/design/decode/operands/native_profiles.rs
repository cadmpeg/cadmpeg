// SPDX-License-Identifier: Apache-2.0
//! The reason of each Extrude and Sweep profile that stays a native pick and
//! that no other loss gives.

use std::collections::HashMap;

use super::face_sources::indexed_operand_headers;
use super::sketch_profiles::{
    composable_sketch_profiles, parse_sketch_profile, separate_sketch_profiles,
};
use crate::container::ContainerScan;
use crate::design::extrusions::Extrusion;
use crate::design::profiles::{PlanarProfileRef, ProfileRef};
use crate::ids::native_stream;
use crate::loss::F3dLossCode;
use crate::records::decal::DesignRecordHeader;
use crate::records::entity_header::DesignEntityHeader;
use crate::records::feature::scope::{DesignParameterScope, DesignScopePayload, DesignSweepScope};
use crate::records::sketch_placement::DesignSketchPlacement;
use crate::records::topology::body_recipe::DesignBodyRecipeOperand;
use crate::records::topology::construction::DesignConstructionOperandGroup;
use crate::records::topology::edge_identity::DesignEdgeOperand;
use crate::records::topology::entity_selection::{
    DesignEntitySelectionOperand, DesignProfileCurveSelection,
};
use crate::records::topology::extrude_selection::{DesignExtrudeOperandRole, DesignOperandRole};
use crate::records::topology::face::DesignFaceOperand;
use crate::records::topology::sketch_profile::DesignSketchProfileOperand;
use cadmpeg_core::container::ContainerRole;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::feature::{Feature, FeatureOperation};
use cadmpeg_ir::design::names::NativeNameValue;
use cadmpeg_ir::design::selection::{OrderedSelection, PickTarget, Picked, Picks};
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
    pub(crate) edges: &'a [DesignEdgeOperand],
    pub(crate) bodies: &'a [DesignBodyRecipeOperand],
    pub(crate) curves: &'a [DesignProfileCurveSelection],
    pub(crate) entities: &'a [DesignEntitySelectionOperand],
    pub(crate) placements: &'a [DesignSketchPlacement],
}

/// The members of the profile groups of one feature, by what they select.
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
    /// Members that select edges by a recipe.
    edges: Vec<u32>,
    /// Members that select a whole body.
    bodies: Vec<u32>,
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
        let native = match &extrusion.profile {
            ProfileRef::Planar(PlanarProfileRef::Native(native)) => Some(native),
            // The design layer states no face of the current model.
            ProfileRef::Planar(PlanarProfileRef::Faces(_)) => None,
            _ => continue,
        };
        let Some(stream) = native_stream(&extrusion.scope.id) else {
            continue;
        };
        let owner = format!("Feature {}", extrusion.feature);
        // The group of a surface Extrude has another role.
        let groups = records.groups_of(extrusion.scope, stream, |group| {
            group.extrude_role() == Some(DesignExtrudeOperandRole::Profile)
                || native == Some(&group.id)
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
        // Each operand of a profile over several Sketches states its own picks,
        // and their losses follow with the regions.
        if extrusion
            .scope
            .extrude_native_profiles()
            .is_some_and(separate_sketch_profiles)
        {
            continue;
        }
        let reason = if native.is_none() {
            "the recipes of its members name faces of the current model and no face of the state before the feature".to_owned()
        } else if let Some(operand) = extrusion.scope.extrude_profile() {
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

/// The records that tell a Sketch operand from a member of an unread form.
pub(crate) struct SketchOperands<'a, 's> {
    pub(crate) scan: &'a ContainerScan<'s>,
    pub(crate) headers: &'a [DesignRecordHeader],
    pub(crate) entities: &'a [DesignEntityHeader],
}

/// One `feature.profile-region-unresolved` note for each Sweep whose section is
/// a native pick outside a Sketch. A member that selects an entity has no note:
/// the entity can be the section.
pub(crate) fn unstated_sweep_profile_losses(
    scopes: &[DesignParameterScope],
    records: &MemberRecords<'_>,
    operands: &SketchOperands<'_, '_>,
) -> Result<Vec<LossNote>, CodecError> {
    let headers = indexed_operand_headers(operands.headers);
    let mut losses = Vec::new();
    for scope in scopes {
        let DesignScopePayload::Sweep(Some(DesignSweepScope {
            construction: Some(_),
            sweep_profile,
        })) = scope.payload()
        else {
            continue;
        };
        let Some(stream) = native_stream(&scope.id) else {
            continue;
        };
        let groups = records.groups_of(scope, stream, |group| {
            group.role() == DesignOperandRole::PROFILE
        });
        let [group] = groups.as_slice() else {
            continue;
        };
        let operand = sweep_profile
            .as_ref()
            .or(group.sketch_profile.as_ref())
            .filter(|operand| group.holds_only(operand.record_index));
        let reason = if let Some(operand) = operand {
            records.unplaced_sketch(stream, operand)
        } else {
            let mut found = Members {
                faces: Vec::new(),
                curves: Vec::new(),
                entities: Vec::new(),
                ..members(scope, stream, &groups, records)
            };
            let mut causes = operands.take(group, stream, &headers, &mut found.unread)?;
            if found != Members::default() {
                causes.push(found.reason());
            }
            (!causes.is_empty()).then(|| causes.join(", and "))
        };
        if let Some(reason) = reason {
            losses.push(F3dLossCode::FeatureProfileRegionUnresolved.note(format!(
                "Feature {} keeps its profile as a native pick: {reason}.",
                crate::record_ids::neutral_feature_id(scope)
            )));
        }
    }
    Ok(losses)
}

impl SketchOperands<'_, '_> {
    /// Takes the Sketch operands of `group` out of its members `unread` and
    /// gives their causes.
    fn take(
        &self,
        group: &DesignConstructionOperandGroup,
        stream: &str,
        headers: &HashMap<(&str, u32), &DesignRecordHeader>,
        unread: &mut Vec<u32>,
    ) -> Result<Vec<String>, CodecError> {
        let mut causes = Vec::new();
        if unread.is_empty() {
            return Ok(causes);
        }
        let Some(entry) = self
            .scan
            .design_stream_entry_for_scope(ContainerRole::Bulkstream, stream)
        else {
            return Ok(causes);
        };
        let bytes = self.scan.entry_bytes(&entry.name)?;
        let (mut absent, mut registered) = (Vec::new(), Vec::new());
        unread.retain(|&record| {
            let operand = headers.get(&(stream, record)).and_then(|header| {
                parse_sketch_profile(
                    bytes,
                    stream,
                    group.scope_reference_ordinal,
                    header,
                    self.entities,
                )
            });
            match operand {
                Some(operand) if operand.sketch_absent => absent.push(record),
                Some(_) => registered.push(record),
                None => return true,
            }
            false
        });
        if !absent.is_empty() {
            causes.push(format!(
                "its members {absent:?} name a Sketch that the Design stream does not register"
            ));
        }
        if !registered.is_empty() {
            causes.push(format!(
                "its members {registered:?} are Sketch operands of a feature with several"
            ));
        }
        Ok(causes)
    }
}

/// Give each Extrude of `features` with a profile pick that names no entity
/// `feature.profile-region-unresolved`, unless a loss of `losses` gives the
/// reason. The records bind the faces of such a profile, and the stored states
/// do not hold them. The picks are resolved in all states before this.
pub(crate) fn charge_unheld_profiles(features: &[Feature], losses: &mut Vec<LossNote>) {
    let mut unheld = Vec::new();
    for feature in features {
        let FeatureOperation::Extrude(extrude) = &feature.definition.operation else {
            continue;
        };
        let picks = native_picks(&extrude.profile);
        let stated = || {
            losses.iter().any(|loss| {
                (loss.code == F3dLossCode::FeaturePickStateUnstored.kind()
                    || REASONS.iter().any(|code| loss.code == code.kind()))
                    && names(&loss.message, feature.id.as_str())
            })
        };
        if picks.is_empty() || stated() {
            continue;
        }
        let records = picks
            .into_iter()
            .filter_map(|pick| match &pick.native.as_ref()?.value {
                NativeNameValue::Integers(records) => Some(records),
                _ => None,
            })
            .flatten()
            .collect::<Vec<_>>();
        let members = if records.is_empty() {
            "its members".to_owned()
        } else {
            format!("its members {records:?}")
        };
        unheld.push(F3dLossCode::FeatureProfileRegionUnresolved.note(format!(
            "Feature {} keeps its profile as a native pick: the stored states before the feature do not hold one entity for each face that {members} select.",
            feature.id
        )));
    }
    losses.extend(unheld);
}

/// The picks of `profile` that name no entity and no owner.
fn native_picks(profile: &OrderedSelection) -> Vec<&Picked> {
    let native = |pick: &&Picked| {
        pick.target == (PickTarget::Native { within: None })
            && pick.context.is_none()
            && pick.resolved.as_ref().is_none_or(Vec::is_empty)
    };
    match &profile.picks {
        Picks::Unread => Vec::new(),
        Picks::Named(picks)
        | Picks::Rule {
            resolved: Some(picks),
            ..
        } => picks.as_slice().iter().filter(native).collect(),
        Picks::Rule { terms, .. } => terms
            .iter()
            .flat_map(|term| term.seeds.as_slice())
            .filter(native)
            .collect(),
    }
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
        let edge = || {
            records.edges.iter().any(|operand| {
                operand.record_index() == record
                    && of_scope(&operand.id, operand.scope_record_index)
            })
        };
        let body = || {
            records.bodies.iter().find(|operand| {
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
            None if edge() => &mut members.edges,
            None => match body() {
                Some(body) if body.resolved_face_slot.is_some() => &mut members.faces,
                Some(_) => &mut members.bodies,
                None => &mut members.unread,
            },
        };
        kind.push(record);
    }
    members
}

/// Whether a name of the recipe of `operand` occurs on a preceding face.
fn names_a_face(operand: &DesignFaceOperand) -> bool {
    operand.recipe_references.iter().any(|reference| {
        !reference.candidate_faces.is_empty() || !reference.alternate_selector_faces.is_empty()
    })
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
                &self.edges,
                "its members",
                " select edges that form no profile",
            ),
            (&self.bodies, "its members", " select whole bodies"),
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
