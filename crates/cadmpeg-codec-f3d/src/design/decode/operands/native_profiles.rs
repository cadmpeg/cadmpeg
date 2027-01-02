// SPDX-License-Identifier: Apache-2.0
//! The reason of each Extrude and Sweep profile that stays a native pick and
//! that no other loss gives.

use super::face_sources::OperandHeaderIndex;
use super::lost_references::LostReferences;
use super::sketch_profiles::{
    composable_sketch_profiles, parse_sketch_profile, separate_sketch_profiles,
};
use crate::container::ContainerScan;
use crate::design::extrusions::Extrusion;
use crate::design::feature_project::sweep_loft::{sole_profile_operand, sweep_groups};
use crate::design::profiles::{PlanarProfileRef, ProfileRef};
use crate::loss::F3dLossCode;
use cadmpeg_core::container::ContainerRole;
use cadmpeg_core::CodecError;
use cadmpeg_f3d_native::ids::native_stream;
use cadmpeg_f3d_native::records::entity_header::DesignEntityHeader;
use cadmpeg_f3d_native::records::feature::scope::{
    DesignParameterScope, DesignScopePayload, DesignSweepScope,
};
use cadmpeg_f3d_native::records::sketch_placement::DesignSketchPlacement;
use cadmpeg_f3d_native::records::topology::body_recipe::DesignBodyRecipeOperand;
use cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandGroup;
use cadmpeg_f3d_native::records::topology::edge_identity::DesignEdgeOperand;
use cadmpeg_f3d_native::records::topology::entity_selection::{
    DesignEntitySelectionOperand, DesignProfileCurveSelection,
};
use cadmpeg_f3d_native::records::topology::extrude_selection::DesignExtrudeOperandRole;
use cadmpeg_f3d_native::records::topology::face::DesignFaceOperand;
use cadmpeg_f3d_native::records::topology::sketch_profile::DesignSketchProfileOperand;
use cadmpeg_ir::design::feature::{Feature, FeatureOperation};
use cadmpeg_ir::design::names::NativeNameValue;
use cadmpeg_ir::design::options::BodyForm;
use cadmpeg_ir::design::selection::{OrderedSelection, PickTarget, Picked, Picks};
use cadmpeg_ir::report::loss::{withdraw_all, LossNote};

const REASONS: [F3dLossCode; 7] = [
    F3dLossCode::FeatureProfileRegionUnresolved,
    F3dLossCode::FeatureExtrudeProfileSketchAbsent,
    F3dLossCode::FeatureExtrudeProfileGroupNative,
    F3dLossCode::FeatureExtrudeProfileFaceSetDisputed,
    F3dLossCode::FeatureExtrudeProfileFaceSearchCapped,
    F3dLossCode::FeatureExtrudeProfileFaceCurved,
    F3dLossCode::FeatureExtrudeSketchTextSkipped,
];

pub(crate) struct MemberRecords<'a> {
    pub(crate) groups: &'a [DesignConstructionOperandGroup],
    pub(crate) faces: &'a [DesignFaceOperand],
    pub(crate) edges: &'a [DesignEdgeOperand],
    pub(crate) bodies: &'a [DesignBodyRecipeOperand],
    pub(crate) curves: &'a [DesignProfileCurveSelection],
    pub(crate) entities: &'a [DesignEntitySelectionOperand],
    pub(crate) placements: &'a [DesignSketchPlacement],
    pub(crate) lost: &'a LostReferences,
}

#[derive(Debug, Default, PartialEq)]
struct Members {
    faces: Vec<u32>,
    cached: Vec<u32>,
    absent: Vec<u32>,
    open: Vec<u32>,
    curves: Vec<u32>,
    entities: Vec<u32>,
    edges: Vec<u32>,
    bodies: Vec<u32>,
    unread: Vec<u32>,
}

pub(crate) fn charge_native_profiles<'e>(
    extrusions: impl IntoIterator<Item = &'e Extrusion<'e>>,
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
            ProfileRef::Planar(PlanarProfileRef::Faces(_)) => None,
            _ => continue,
        };
        let Some(stream) = native_stream(&extrusion.scope.id) else {
            continue;
        };
        let owner = format!("Feature {}", extrusion.feature);
        let groups = records.groups_of(extrusion.scope, stream, |group| {
            group.extrude_role() == Some(DesignExtrudeOperandRole::Profile)
                || native == Some(&group.id)
        });
        let mut stated = false;
        for loss in &mut reasons {
            if loss.is_about(&extrusion.feature) {
                stated = true;
            } else if groups.iter().any(|group| loss.is_about(&group.id)) {
                loss.message = format!("{owner}: {}", loss.message);
                loss.entity = Some(extrusion.feature.as_str().to_owned());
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
        unstated.push(
            F3dLossCode::FeatureProfileRegionUnresolved
                .note(format!(
                    "{owner} keeps its profile as a native pick: {reason}."
                ))
                .with_entity(extrusion.feature.as_str()),
        );
    }
    losses.extend(unstated);
}

pub(crate) struct SketchOperands<'a, 's> {
    pub(crate) scan: &'a ContainerScan<'s>,
    pub(crate) headers: &'a OperandHeaderIndex<'a>,
    pub(crate) entities: &'a [DesignEntityHeader],
}

pub(crate) fn unstated_sweep_profile_losses(
    scopes: &[DesignParameterScope],
    records: &MemberRecords<'_>,
    operands: &SketchOperands<'_, '_>,
) -> Result<Vec<LossNote>, CodecError> {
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
        let groups = sweep_groups(
            &records.groups_of(scope, stream, |_| true),
            sweep_profile.as_ref().map(|profile| profile.record_index),
        )
        .sections;
        let [group] = groups.as_slice() else {
            continue;
        };
        let operand = sole_profile_operand(sweep_profile.as_ref(), group);
        let reason = if let Some(operand) = operand {
            records.unplaced_sketch(stream, operand)
        } else {
            let mut found = Members {
                faces: Vec::new(),
                curves: Vec::new(),
                entities: Vec::new(),
                ..members(scope, stream, &groups, records)
            };
            let mut causes = operands.take(group, stream, operands.headers, &mut found.unread)?;
            if found != Members::default() {
                causes.push(found.reason());
            }
            (!causes.is_empty()).then(|| causes.join(", and "))
        };
        if let Some(reason) = reason {
            let feature = crate::record_ids::neutral_feature_id(scope);
            losses.push(
                F3dLossCode::FeatureProfileRegionUnresolved
                    .note(format!(
                        "Feature {feature} keeps its profile as a native pick: {reason}."
                    ))
                    .with_entity(feature.as_str()),
            );
        }
    }
    Ok(losses)
}

impl SketchOperands<'_, '_> {
    fn take(
        &self,
        group: &DesignConstructionOperandGroup,
        stream: &str,
        headers: &OperandHeaderIndex,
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

pub(crate) fn charge_unheld_profiles(features: &[Feature], losses: &mut Vec<LossNote>) {
    let along_curves = features
        .iter()
        .filter(|feature| runs_along_its_curves(feature))
        .map(|feature| feature.id.as_str().to_owned())
        .collect();
    withdraw_all(
        losses,
        &F3dLossCode::FeatureProfileRegionUnresolved.kind(),
        &along_curves,
    );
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
                    && loss.is_about(&feature.id)
            })
        };
        if picks.is_empty() || stated() {
            continue;
        }
        let records = picks
            .into_iter()
            .filter_map(|pick| match &pick.native.as_ref()?.value {
                NativeNameValue::Integers(values) => match values.as_slice() {
                    [record] => Some(*record),
                    // Not a record: the slot of a held face or edge.
                    _ => None,
                },
                _ => None,
            })
            .collect::<Vec<_>>();
        let members = if records.is_empty() {
            "its members".to_owned()
        } else {
            format!("its members {records:?}")
        };
        unheld.push(F3dLossCode::FeatureProfileRegionUnresolved.note(format!(
            "Feature {} keeps its profile as a native pick: the stored states before the feature do not hold one entity for each face that {members} select.",
            feature.id
        )).with_entity(feature.id.as_str()));
    }
    losses.extend(unheld);
}

/// Whether `feature` is a surface or a wall along Sketch curves, all of which
/// its profile names. Such a profile needs no region.
fn runs_along_its_curves(feature: &Feature) -> bool {
    let FeatureOperation::Extrude(extrude) = &feature.definition.operation else {
        return false;
    };
    let Picks::Named(picks) = &extrude.profile.picks else {
        return false;
    };
    let picks = picks.as_slice();
    matches!(
        extrude.output.body,
        Some(BodyForm::Thin(_) | BodyForm::Sheet)
    ) && !picks.is_empty()
        && picks
            .iter()
            .all(|pick| matches!(pick.target, PickTarget::SketchEntity(_)))
}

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

impl<'a> MemberRecords<'a> {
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
            Some(_) if records.lost.uses_cache(stream, record) => &mut members.cached,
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
                &self.cached,
                "the design uses the geometry that it cached for its members",
                "",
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
