// SPDX-License-Identifier: Apache-2.0
//! Loft and circular sweep construction from typed operands and owned result faces.

use crate::feature::operation::{BodyBoolean, Operation};
use cadmpeg_core::{decode::DecodeContext, CodecError};

use super::super::{
    body_result, feature_result, resolve_property, result::FeatureResult, FeatureFamily,
    PmDcFeature, PmDcFeatureLabel, PmDcFeatureProperty, PmDcFeaturePropertyKind,
    PmDcFeatureReferenceFamily, ProjectionIndex,
};
use crate::sketch::read::ReadSketch;
use std::collections::BTreeMap;

use super::controls::{self, NativeReason};
use super::ResolvedSelection;

pub(super) mod evidence;

pub(in crate::feature) fn project<'a>(
    ctx: &DecodeContext<'_>,
    source: &PmDcFeature,
    label: &PmDcFeatureLabel,
    index: &ProjectionIndex<'_>,
    family: FeatureFamily,
    type_at: impl Fn(u32) -> Option<&'a str>,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Option<Result<FeatureResult, CodecError>> {
    let mut pending_loss = None;
    match family {
        FeatureFamily::Sweep => match super::sweep::project(source, label, index) {
            Ok(law_loss) => pending_loss = law_loss,
            Err(reason) => {
                losses.push(reason.note());
                resolve_refused_selections(source, label, index, family);
                return None;
            }
        },
        FeatureFamily::Loft => match loft(ctx, source, label, index, type_at, losses) {
            Ok(face_loop_loss) => pending_loss = face_loop_loss,
            Err(Refusal::Native(reason)) => {
                let mut loss = reason.note();
                if matches!(reason, NativeReason::ResultStateBounded(_)) {
                    loss.message = format!("{} Feature {}.", loss.message, source.id());
                }
                losses.push(loss);
                resolve_refused_selections(source, label, index, family);
                return None;
            }
            Err(Refusal::Codec(error)) => return Some(Err(error)),
        },
        FeatureFamily::SurfaceLoft => match surface_loft(source, label, index, type_at) {
            Ok(()) => {}
            Err(_) => return None,
        },
        _ => return None,
    }
    let projected = result(ctx, source, index, family, losses);
    if matches!(projected, Some(Ok(_))) {
        losses.extend(pending_loss);
    }
    projected
}

/// Whether an earlier feature names the result wrapper of a surface loft. The
/// loft then stays native, and its note names the part-operation rule as the
/// cause; the feature counts toward the surface-loft operation refusals.
pub(in crate::feature) fn refuse_used_wrapper(
    source: &PmDcFeature,
    features: &[PmDcFeature],
    positions: &std::collections::HashMap<(&str, u32), u64>,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> bool {
    let used = controls::wrapper_used_earlier(source, features, |other| {
        positions
            .get(&(
                other.identity.segment_token.as_str(),
                other.identity.record_ordinal,
            ))
            .copied()
    });
    if used {
        losses.push(crate::loss::InventorLossCode::FeatureSurfaceLoftOperationAssumed.note(
            "Surface loft retained natively: an earlier feature names its result wrapper, so the creation-or-combination rule of part-operation value 5 is open.",
        ));
    }
    used
}

/// The result of a loft or sweep whose operation is admitted.
fn result(
    ctx: &DecodeContext<'_>,
    source: &PmDcFeature,
    index: &ProjectionIndex<'_>,
    family: FeatureFamily,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Option<Result<FeatureResult, CodecError>> {
    let result = if matches!(family, FeatureFamily::SurfaceLoft) {
        body_result(ctx, source, family.output_slot(source), index)
    } else {
        feature_result(ctx, source, family.output_slot(source), index)
    };
    let result = match result {
        Some(Ok(value)) => value,
        Some(Err(error)) => return Some(Err(error)),
        None if matches!(family, FeatureFamily::SurfaceLoft) => return None,
        None => {
            losses.push(if matches!(family, FeatureFamily::Sweep) {
                super::sweep::NativeReason::ResultIdentity.note()
            } else {
                NativeReason::ResultIdentity.note()
            });
            return None;
        }
    };
    if let Err(error) = ctx.charge_entities(1, "project Inventor loft or sweep") {
        return Some(Err(error));
    }
    if matches!(family, FeatureFamily::SurfaceLoft) {
        losses.push(crate::loss::InventorLossCode::FeatureSurfaceLoftOperationAssumed.note(
            "Surface loft reads part-operation value 5 as a new-body creation; the creation-or-combination rule is open.",
        ));
        losses.push(crate::loss::InventorLossCode::FeatureSurfaceLoftFaceLoopNative.note(
            "Surface loft retains its face-loop section selection; the selected loop has no resolved neutral profile.",
        ));
    }
    Some(Ok(result))
}

/// Why a loft is not typed.
enum Refusal {
    /// The loft stays native.
    Native(NativeReason),
    /// The decode fails.
    Codec(CodecError),
}

impl From<NativeReason> for Refusal {
    fn from(reason: NativeReason) -> Self {
        Self::Native(reason)
    }
}

/// The numeric parameter record and solved value that `reference` selects.
fn section_parameter<'a>(
    token: &str,
    reference: crate::pmdc::PmDcReference,
    index: &'a ProjectionIndex<'a>,
) -> Option<(
    &'a crate::design::PmDcParameter,
    &'a crate::design::ParameterValue,
)> {
    let parameter = index
        .parameters
        .get(&(token, reference.record_ordinal()?))?
        .as_ref()?;
    let value = index.parameter_values.get(parameter.id().as_str())?;
    Some((*parameter, value))
}

struct FaceLoopOperands<'a> {
    sketch_ordinal: u32,
    sketch: &'a ReadSketch,
    sketch_link: u32,
    loop_link: u32,
    sketch_read: super::super::maps::ProfileRead,
    loop_read: super::super::maps::ProfileRead,
    edge_count: usize,
}

fn face_loop_operands<'a, 't>(
    source: &PmDcFeature,
    label: &PmDcFeatureLabel,
    index: &'a ProjectionIndex<'_>,
    admitted: controls::FaceLoopSections,
    type_at: impl Fn(u32) -> Option<&'t str>,
    require_whole_sketch: bool,
) -> Result<FaceLoopOperands<'a>, NativeReason> {
    let token = source.identity.segment_token.as_str();
    let sketches = participant_sketches(source, label, index);
    let [(sketch_ordinal, sketch)] = sketches.as_slice() else {
        return Err(NativeReason::Profile);
    };
    if !controls::face_loop_participant(label, *sketch_ordinal, type_at) {
        return Err(NativeReason::Profile);
    }
    let sketch_link = admitted
        .sketch
        .entity_link
        .record_ordinal()
        .ok_or(NativeReason::Profile)?;
    let loop_link = admitted
        .face_loop
        .entity_link
        .record_ordinal()
        .ok_or(NativeReason::Profile)?;
    if sketch_link == loop_link {
        return Err(NativeReason::Profile);
    }
    let sketch_read = index
        .profiles
        .regions(token, *sketch_ordinal, sketch, &[sketch_link])
        .ok_or(NativeReason::Profile)?;
    if require_whole_sketch
        && index
            .profiles
            .whole_sketch(token, *sketch_ordinal, sketch)
            .is_none_or(|whole| whole != sketch_read)
    {
        return Err(NativeReason::Profile);
    }
    let edge_count = index
        .profiles
        .numbered_edge_count(token, loop_link)
        .ok_or(NativeReason::Profile)?;
    let section = resolve_property(token, admitted.face_loop.record.index(), index)
        .ok_or(NativeReason::SectionRecord)?;
    let loop_read = super::super::maps::ProfileRead::Native(section.id());
    Ok(FaceLoopOperands {
        sketch_ordinal: *sketch_ordinal,
        sketch,
        sketch_link,
        loop_link,
        sketch_read,
        loop_read,
        edge_count,
    })
}

/// A positional surface loft: one sketch-wire section and one face-loop
/// section. The sketch section selects the whole single closed profile of its
/// consumed sketch.
/// The face-loop section stays a native reference to its section record. The
/// second label participant has the face-loop participant type, and the two
/// sections select different wires.
fn surface_loft<'a>(
    source: &PmDcFeature,
    label: &PmDcFeatureLabel,
    index: &ProjectionIndex<'_>,
    type_at: impl Fn(u32) -> Option<&'a str>,
) -> Result<(), NativeReason> {
    let token = source.identity.segment_token.as_str();
    let admitted = controls::surface_sections(
        source,
        |reference| resolve_property(token, reference.index(), index),
        |reference| section_parameter(token, reference, index),
    )?;
    let operands = face_loop_operands(source, label, index, admitted, type_at, true)?;
    let sections = if admitted.sketch_first {
        vec![operands.sketch_read, operands.loop_read]
    } else {
        vec![operands.loop_read, operands.sketch_read]
    };
    index.note_operation(
        &source.id(),
        Operation::Loft {
            sections,
            op: BodyBoolean::NewBody,
            solid: false,
        },
    );
    Ok(())
}

fn loft<'a>(
    ctx: &DecodeContext<'_>,
    source: &PmDcFeature,
    label: &PmDcFeatureLabel,
    index: &ProjectionIndex<'_>,
    type_at: impl Fn(u32) -> Option<&'a str>,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Result<Option<cadmpeg_ir::report::loss::LossNote>, Refusal> {
    let token = source.identity.segment_token.as_str();
    let (solid_sections, op) = controls::sections(
        source,
        |reference| resolve_property(token, reference.index(), index),
        |reference| section_parameter(token, reference, index),
    )?;
    let (section_reads, section_sources, section_curves, section_wires, pending_loss) =
        match solid_sections {
            controls::SolidSections::Sketches(links) => {
                let sketches = participant_sketches(source, label, index);
                let mut section_reads = Vec::new();
                let mut section_sources = Vec::new();
                let mut section_curves = Vec::new();
                let mut section_wires = Vec::new();
                for entity_link in links {
                    let link_ordinal = entity_link.record_ordinal().ok_or(NativeReason::Profile)?;
                    let mut profiles = sketches
                        .iter()
                        .filter_map(|(ordinal, sketch)| {
                            let read =
                                index
                                    .profiles
                                    .regions(token, *ordinal, sketch, &[link_ordinal])?;
                            Some((*ordinal, *sketch, read))
                        })
                        .collect::<Vec<_>>();
                    if profiles.len() != 1 {
                        return Err(NativeReason::Profile.into());
                    }
                    let (ordinal, sketch, profile) = profiles.pop().ok_or(NativeReason::Profile)?;
                    section_sources.push(
                        index
                            .sketches
                            .get(&(token, ordinal))
                            .and_then(Option::as_ref)
                            .ok_or(NativeReason::Profile)?
                            .header
                            .source_index,
                    );
                    section_curves
                        .push(index.profiles.curve_names(token, ordinal, sketch, &profile));
                    section_wires.push(link_ordinal);
                    section_reads.push(profile);
                }
                let section_sources: [u32; 2] = section_sources
                    .try_into()
                    .map_err(|_| NativeReason::ResultTopology)?;
                let section_curves: [Vec<i64>; 2] = section_curves
                    .try_into()
                    .map_err(|_| NativeReason::ResultTopology)?;
                let section_wires: [u32; 2] = section_wires
                    .try_into()
                    .map_err(|_| NativeReason::ResultTopology)?;
                (
                    section_reads,
                    section_sources,
                    section_curves,
                    section_wires,
                    None,
                )
            }
            controls::SolidSections::FaceLoop(admitted) => {
                let operands = face_loop_operands(source, label, index, admitted, type_at, false)?;
                let sketch_source = index
                    .sketches
                    .get(&(token, operands.sketch_ordinal))
                    .and_then(Option::as_ref)
                    .ok_or(NativeReason::Profile)?
                    .header
                    .source_index;
                let loop_source = admitted.face_loop.source_index;
                let sketch_curves = index.profiles.curve_names(
                    token,
                    operands.sketch_ordinal,
                    operands.sketch,
                    &operands.sketch_read,
                );
                let edge_count =
                    i64::try_from(operands.edge_count).map_err(|_| NativeReason::Profile)?;
                let loop_curves = (1..=edge_count).collect::<Vec<_>>();
                let (section_reads, section_sources, section_curves, section_wires) =
                    if admitted.sketch_first {
                        (
                            vec![operands.sketch_read, operands.loop_read],
                            [sketch_source, loop_source],
                            [sketch_curves, loop_curves],
                            [operands.sketch_link, operands.loop_link],
                        )
                    } else {
                        (
                            vec![operands.loop_read, operands.sketch_read],
                            [loop_source, sketch_source],
                            [loop_curves, sketch_curves],
                            [operands.loop_link, operands.sketch_link],
                        )
                    };
                let loss = crate::loss::InventorLossCode::FeatureLoftFaceLoopNative.note(format!(
                    "Solid loft {} retains its face-loop section natively as an opaque section record.",
                    source.id()
                ));
                (
                    section_reads,
                    section_sources,
                    section_curves,
                    section_wires,
                    Some(loss),
                )
            }
        };
    let curves = |section: usize| section_curves.get(section).cloned().unwrap_or_default();
    let curve_points = |section: usize, associative_id: i64| {
        section_wires
            .get(section)
            .map_or_else(Vec::new, |link_ordinal| {
                index
                    .profiles
                    .wire_curve_points(token, *link_ordinal, associative_id)
            })
    };
    let proof = match op {
        BodyBoolean::Join => evidence::loft_join_proof(
            ctx,
            index.result_states,
            source.header.source_index,
            section_sources,
            curves,
            curve_points,
        ),
        _ => evidence::loft_proof(
            ctx,
            index.result_model,
            index.result_states,
            source.header.source_index,
            section_sources,
            curves,
            curve_points,
        ),
    };
    proof.map_err(|failure| match failure {
        evidence::Unproved::Result => Refusal::Native(NativeReason::ResultTopology),
        evidence::Unproved::NotJoined => Refusal::Native(NativeReason::ResultJoin),
        evidence::Unproved::StateFailed => Refusal::Native(NativeReason::ResultStateFailed),
        evidence::Unproved::Bounded(limit) => {
            Refusal::Native(NativeReason::ResultStateBounded(limit))
        }
        evidence::Unproved::Codec(error) => Refusal::Codec(error),
    })?;
    index.note_operation(
        &source.id(),
        Operation::Loft {
            sections: section_reads,
            op,
            solid: true,
        },
    );
    if let Some(model) = index.result_model {
        losses.extend(evidence::final_model_loss(
            model,
            &source.id(),
            source.header.source_index,
            section_sources,
            curves,
            curve_points,
        ));
    }
    Ok(pending_loss)
}

pub(super) fn participant_sketches<'a>(
    source: &PmDcFeature,
    label: &PmDcFeatureLabel,
    index: &'a ProjectionIndex<'a>,
) -> Vec<(u32, &'a ReadSketch)> {
    label
        .participants
        .references()
        .iter()
        .filter_map(|reference| {
            let ordinal = reference.record_ordinal()?;
            let raw = index
                .sketches
                .get(&(source.identity.segment_token.as_str(), ordinal))?
                .as_ref()?;
            let id = index.sketch_ids.get(raw.id().as_str())?;
            Some((ordinal, *index.sketches_by_id.get(id.as_str())?))
        })
        .collect()
}

pub(super) fn zero_control(
    property: &crate::feature::PmDcFeatureProperty,
    type_id: [u8; 16],
    expected_type: i16,
) -> bool {
    property.identity.type_id.as_str() == crate::pmdc::type_id_string(type_id)
        && matches!(property.kind, crate::feature::PmDcFeaturePropertyKind::Enumeration { family: crate::feature::PmDcFeatureEnumFamily::Auxiliary, type_value, value: 0 } if type_value == expected_type)
}

/// Resolve the selections of a refused sweep or solid loft through the
/// profile joins, and keep each resolved read by the id of the selection
/// record that states it. The design projection emits a resolved read where
/// the join holds and keeps the selection unread where it does not, so a
/// read is kept only under the joins an admitted operand uses.
fn resolve_refused_selections(
    source: &PmDcFeature,
    label: &PmDcFeatureLabel,
    index: &ProjectionIndex<'_>,
    family: FeatureFamily,
) {
    let token = source.identity.segment_token.as_str();
    let sketches = participant_sketches(source, label, index);
    // The profile joins append the loops they discover to the sketch profile
    // tables; restore them so a refused operand leaves no side effect on the
    // selections of later features.
    let added = index.profiles.added_loops();
    let mut reads = index.selection_reads.borrow_mut();
    match family {
        FeatureFamily::Sweep => {
            // The section is the first selection of the slot-0 boundary patch.
            if let Some(record) =
                crate::feature::slot_property(source, 0, index).and_then(|boundary| {
                    let PmDcFeaturePropertyKind::References {
                        family: PmDcFeatureReferenceFamily::BoundaryPatch,
                        items,
                    } = &boundary.kind
                    else {
                        return None;
                    };
                    items
                        .references()
                        .first()
                        .and_then(|item| resolve_property(token, item.index(), index))
                })
            {
                resolve_profile_selection(record, token, &sketches, index, &mut reads);
            }
            // The path, and the guide rail of slot 11.
            for slot in [1, 11] {
                if let Some(record) = crate::feature::slot_property(source, slot, index) {
                    resolve_path_selection(record, token, &sketches, index, &mut reads, slot == 1);
                }
            }
        }
        FeatureFamily::Loft => {
            // The sections of slot 0, and the guide rails or the centre line
            // of slot 7.
            for slot in [0, 7] {
                let Some(list) = crate::feature::slot_property(source, slot, index) else {
                    continue;
                };
                let PmDcFeaturePropertyKind::References {
                    family: PmDcFeatureReferenceFamily::LoftSections,
                    items,
                } = &list.kind
                else {
                    continue;
                };
                for member in items.references() {
                    let Some(record) = resolve_property(token, member.index(), index) else {
                        continue;
                    };
                    if slot == 0 {
                        resolve_profile_selection(record, token, &sketches, index, &mut reads);
                    } else {
                        resolve_path_selection(record, token, &sketches, index, &mut reads, false);
                    }
                }
            }
        }
        _ => {}
    }
    index.profiles.restore_added_loops(added);
}

/// The kernel-entity link ordinal of a selection record that states a
/// zero-value selection over a keyed wire.
fn selection_link_ordinal(record: &PmDcFeatureProperty) -> Option<u32> {
    let link = match record.kind {
        PmDcFeaturePropertyKind::ProfileSelection {
            entity_link,
            value: 0,
        } => entity_link,
        PmDcFeaturePropertyKind::LoftSection {
            entity_link,
            value: 0,
            map_value: 0,
            ..
        } => entity_link,
        _ => return None,
    };
    if link.index() == 0 {
        return None;
    }
    link.record_ordinal()
}

/// Whether a loft-section record states a sketch wire, so that its keyed wire
/// can join to the curves of a consumed sketch. A face-loop section stores its
/// own source index, and source index 1 cannot be told apart from a sketch
/// wire, so both forms stay unresolved.
fn states_sketch_wire(record: &PmDcFeatureProperty) -> bool {
    let PmDcFeaturePropertyKind::LoftSection { source_value, .. } = record.kind else {
        return true;
    };
    source_value == 1 && record.header.source_index != 1
}

/// Resolve a section selection to the sketch region its keyed wire bounds in
/// one consumed planar sketch, under the boundary-patch join. A selection
/// that no consumed sketch resolves, or that two resolve, stays unresolved.
fn resolve_profile_selection(
    record: &PmDcFeatureProperty,
    token: &str,
    sketches: &[(u32, &ReadSketch)],
    index: &ProjectionIndex<'_>,
    reads: &mut BTreeMap<String, ResolvedSelection>,
) {
    if !states_sketch_wire(record) {
        return;
    }
    let Some(link) = selection_link_ordinal(record) else {
        return;
    };
    let mut found = sketches
        .iter()
        .filter_map(|(ordinal, sketch)| index.profiles.regions(token, *ordinal, sketch, &[link]));
    let Some(read) = found.next() else {
        return;
    };
    if found.next().is_some() {
        return;
    }
    reads.insert(record.id(), ResolvedSelection::Profile(read));
}

/// Resolve a path selection to the whole sketch curves its keyed wire runs
/// along in one consumed sketch. A sweep path also keeps its stored straight
/// wire edges when they join no sketch curve; a guide rail or centre line
/// keeps only the sketch curve join. Any other wire stays unresolved.
fn resolve_path_selection(
    record: &PmDcFeatureProperty,
    token: &str,
    sketches: &[(u32, &ReadSketch)],
    index: &ProjectionIndex<'_>,
    reads: &mut BTreeMap<String, ResolvedSelection>,
    allow_wire: bool,
) {
    if !states_sketch_wire(record) {
        return;
    }
    let Some(link) = selection_link_ordinal(record) else {
        return;
    };
    let Some(path) = index
        .profiles
        .selected_path(token, link, record.id(), sketches)
    else {
        return;
    };
    let keep = match &path.reference {
        crate::feature::operation::PathRead::Curves { .. } => true,
        crate::feature::operation::PathRead::Wire { .. } => allow_wire,
        crate::feature::operation::PathRead::Native(_) => false,
    };
    if keep {
        reads.insert(record.id(), ResolvedSelection::Path(path.reference));
    }
}

#[cfg(test)]
mod tests;
