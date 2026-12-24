// SPDX-License-Identifier: Apache-2.0
//! The reason of each Extrude profile that stays a native pick and that no
//! reader of its selection charges.

use std::collections::HashMap;

use super::face_sources::indexed_operand_headers;
use super::sketch_profiles::{composable_sketch_profiles, sketchless_profile_selection_asset};
use crate::container::ContainerScan;
use crate::design::extrusions::Extrusion;
use crate::design::profiles::{PlanarProfileRef, ProfileRef};
use crate::ids::native_stream;
use crate::loss::F3dLossCode;
use crate::metastream::IndexedRecordOffsets;
use crate::records::decal::DesignRecordHeader;
use crate::records::sketch_placement::DesignSketchPlacement;
use crate::records::topology::construction::DesignConstructionOperandGroup;
use crate::records::topology::entity_selection::DesignProfileCurveSelection;
use crate::records::topology::extrude_selection::DesignExtrudeOperandRole;
use crate::records::topology::face::DesignFaceOperand;
use cadmpeg_core::container::ContainerRole;
use cadmpeg_core::CodecError;
use cadmpeg_ir::report::loss::LossNote;

/// The records that the members of a profile group name.
pub(crate) struct MemberRecords<'a> {
    pub(crate) groups: &'a [DesignConstructionOperandGroup],
    pub(crate) headers: &'a [DesignRecordHeader],
    pub(crate) faces: &'a [DesignFaceOperand],
    pub(crate) curves: &'a [DesignProfileCurveSelection],
    pub(crate) placements: &'a [DesignSketchPlacement],
}

/// The members of the profile groups of one Extrude that name no face.
#[derive(Debug, Default, PartialEq)]
struct Members {
    /// Members whose face names occur on no face of the preceding state.
    absent: Vec<u32>,
    /// Members whose face names occur there and select no one face.
    open: Vec<u32>,
    /// Members of a record form that no reader takes.
    unread: Vec<u32>,
}

/// One `feature.profile-region-unresolved` note for each Extrude whose profile
/// is a native pick without a reason. The readers of Sketch curve selections,
/// of selections without a Sketch and of operands of an unregistered Sketch
/// charge their own reasons.
pub(crate) fn unstated_profile_losses(
    scan: &ContainerScan,
    extrusions: &[Extrusion<'_>],
    records: &MemberRecords<'_>,
) -> Result<Vec<LossNote>, CodecError> {
    let headers = indexed_operand_headers(records.headers);
    let mut offsets = HashMap::new();
    let mut losses = Vec::new();
    for extrusion in extrusions {
        let ProfileRef::Planar(PlanarProfileRef::Native(_)) = &extrusion.profile else {
            continue;
        };
        let Some(stream) = native_stream(&extrusion.scope.id) else {
            continue;
        };
        let reason = if let Some(operand) = extrusion.scope.extrude_profile() {
            let placed = records.placements.iter().any(|placement| {
                native_stream(&placement.id) == Some(stream)
                    && placement.entity_id == operand.entity_id
            });
            (!placed).then(|| {
                format!(
                    "the Sketch {} that its operand names has no placement",
                    operand.entity_id.as_str()
                )
            })
        } else if let Some(operands) = extrusion.scope.extrude_native_profiles() {
            composable_sketch_profiles(operands).then(|| {
                format!(
                    "the regions of its {} Sketch-profile operands do not resolve to one selection",
                    operands.len()
                )
            })
        } else {
            let sketchless = |record: u32| -> Result<bool, CodecError> {
                let Some((header, entry)) = headers
                    .get(&(stream, record))
                    .zip(scan.design_stream_entry_for_scope(ContainerRole::Bulkstream, stream))
                else {
                    return Ok(false);
                };
                let bytes = scan.entry_bytes(&entry.name)?;
                let offsets = offsets
                    .entry(stream)
                    .or_insert_with(|| IndexedRecordOffsets::build(bytes));
                Ok(sketchless_profile_selection_asset(bytes, offsets, header).is_some())
            };
            members(extrusion, stream, records, sketchless)?.and_then(|members| members.reason())
        };
        if let Some(reason) = reason {
            losses.push(F3dLossCode::FeatureProfileRegionUnresolved.note(format!(
                "Feature {} keeps its profile as a native pick: {reason}.",
                extrusion.feature
            )));
        }
    }
    Ok(losses)
}

/// The members of the profile groups of `extrusion`. `None` where a member is
/// a Sketch curve selection or a selection that names no Sketch.
fn members(
    extrusion: &Extrusion<'_>,
    stream: &str,
    records: &MemberRecords<'_>,
    mut sketchless: impl FnMut(u32) -> Result<bool, CodecError>,
) -> Result<Option<Members>, CodecError> {
    let scope = extrusion.scope.record_index;
    let groups = records
        .groups
        .iter()
        .filter(|group| {
            group.scope_record_index == scope
                && group.extrude_role() == Some(DesignExtrudeOperandRole::Profile)
                && native_stream(&group.id) == Some(stream)
        })
        .collect::<Vec<_>>();
    let mut members = Members::default();
    for record in groups
        .iter()
        .flat_map(|group| group.members())
        .map(|member| member.value)
        .filter(|record| !groups.iter().any(|group| group.record_index == *record))
    {
        let curves = records.curves.iter().any(|selection| {
            selection.record_index == record
                && selection.scope_record_index == scope
                && native_stream(&selection.id) == Some(stream)
        });
        if curves || sketchless(record)? {
            return Ok(None);
        }
        let face = records.faces.iter().find(|operand| {
            operand.record_index() == record
                && operand.scope_record_index == scope
                && native_stream(&operand.id) == Some(stream)
        });
        match face {
            None => members.unread.push(record),
            Some(face)
                if !face.resolved_face_slots.is_empty() || face.resolved_active_face.is_some() => {}
            Some(face) if names_a_face(face) => members.open.push(record),
            Some(_) => members.absent.push(record),
        }
    }
    Ok(Some(members))
}

/// Whether a name of the recipe of `operand` occurs on a face of the state
/// before its feature.
fn names_a_face(operand: &DesignFaceOperand) -> bool {
    operand
        .recipe_references
        .iter()
        .any(|reference| !reference.candidate_faces.is_empty())
}

impl Members {
    fn reason(&self) -> Option<String> {
        let mut causes = Vec::new();
        if !self.unread.is_empty() {
            causes.push(format!(
                "the selections of its members {:?} are not read",
                self.unread
            ));
        }
        if !self.absent.is_empty() {
            causes.push(format!(
                "no face of the state before it carries a name that the recipes of its members {:?} store",
                self.absent
            ));
        }
        if !self.open.is_empty() {
            causes.push(format!(
                "the recipes of its members {:?} name faces of the state before it and select no one face",
                self.open
            ));
        }
        (!causes.is_empty()).then(|| causes.join(", and "))
    }
}

#[cfg(test)]
mod tests;
