// SPDX-License-Identifier: Apache-2.0
//! Datum tags and their bounded leader references.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_ir::design::options::NativeOptions;
use std::cell::LazyCell;
use std::collections::{BTreeMap, HashMap};

use cadmpeg_core::decode::{insert_unique, DecodeContext};
use cadmpeg_core::CodecError;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::PmiId;
use cadmpeg_ir::pmi::{PmiAnnotation, PmiDefinition, PmiTarget};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::{AnnotationBuilder, Exactness};

use crate::container::ContainerScan;
use crate::feature::pmi_datums::{datum_tags, DatumTagIdentity, DatumTagOutcome};
use crate::loss::CreoLossCode;

use super::targets::{attached_face, TargetIndex, SURFACE_ATTACHMENT};

const DIMENSION_LEADER: u32 = 5;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DatumJoin {
    Existing(usize),
    New,
    Separate,
}

fn datum_join(
    label_roster_complete: bool,
    unique_tag_label: bool,
    datum_indices: &HashMap<String, Option<usize>>,
    identification: &str,
) -> DatumJoin {
    if !label_roster_complete || !unique_tag_label {
        return DatumJoin::Separate;
    }
    match datum_indices.get(identification) {
        Some(Some(index)) => DatumJoin::Existing(*index),
        Some(None) => DatumJoin::Separate,
        None => DatumJoin::New,
    }
}

#[cfg(test)]
mod tests;

pub(in crate::decode) fn transfer(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan<'_>,
    dimension_targets: &BTreeMap<u32, Vec<PmiTarget>>,
    ir: &mut CadIr,
    annotations: &mut AnnotationBuilder,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let mut sections = Vec::new();
    for name in ["BasFullData", "FullMData"] {
        let Some(section) = super::section(scan, name) else {
            continue;
        };
        sections.push((name, datum_tags(ctx, section)?));
    }

    let label_roster_complete = sections
        .iter()
        .all(|(_, outcome)| outcome.label_roster_complete());
    let mut unique_tag_labels = BTreeMap::new();
    for (_, outcome) in &sections {
        if let DatumTagOutcome::Decoded { tags, .. } = outcome {
            let labels = tags.iter().map(|tag| (tag.identification.clone(), ()));
            cadmpeg_core::decode::extend_unique(&mut unique_tag_labels, labels);
        }
    }

    let mut datum_indices = HashMap::new();
    for (index, item) in ir.model.pmi.iter().enumerate() {
        if let PmiDefinition::Datum {
            identification: Some(identification),
        } = &item.definition
        {
            insert_unique(
                &mut datum_indices,
                identification.as_str().to_owned(),
                index,
            );
        }
    }

    let geometry = &ir.geometry;
    let index = LazyCell::new(|| TargetIndex::new(geometry));
    let mut decoded_tags = 0_usize;
    let mut definition_slot_joins = Vec::new();
    let mut target_uses = TargetUses::default();
    let mut unresolved_label_joins = Vec::new();
    for (name, outcome) in sections {
        match outcome {
            DatumTagOutcome::AbsentOrEmpty => {}
            DatumTagOutcome::Unresolved { populated_slots } => {
                let message = match populated_slots {
                    Some(count) => format!(
                        "The datum-tag array of {name} has {count} populated slot(s) with unresolved contents."
                    ),
                    None => format!("The populated datum-tag array of {name} could not be bounded."),
                };
                losses.push(CreoLossCode::PmiDatumTargetUnresolved.note(message));
            }
            DatumTagOutcome::Decoded {
                tags,
                unresolved_populated_slots,
                ..
            } => {
                if unresolved_populated_slots != 0 {
                    losses.push(CreoLossCode::PmiDatumTargetUnresolved.note(format!(
                        "{unresolved_populated_slots} populated datum-tag slot(s) of {name} have unresolved definition joins."
                    )));
                }
                for tag in &tags {
                    let tag_name =
                        format!("{} ({name} byte {})", tag.identification, tag.source_offset);
                    let selected = datum_target(tag, &index, dimension_targets, losses);
                    let target = selected.faces();
                    let join = datum_join(
                        label_roster_complete,
                        unique_tag_labels.get(&tag.identification) == Some(&Some(())),
                        &datum_indices,
                        &tag.identification,
                    );
                    let id = if let DatumJoin::Existing(index) = join {
                        let item = ir.model.pmi.get_mut(index).ok_or_else(|| {
                            CodecError::malformed("invalid Creo datum join index")
                        })?;
                        for face in &target {
                            if !item.targets.iter().any(|target| &target.entity == face) {
                                item.targets.push(face.clone().into());
                            }
                        }
                        item.id.clone()
                    } else {
                        let id = PmiId::try_from(format!(
                            "creo:annotation:pmi#tag:{name}:{}",
                            tag.source_offset
                        ))
                        .map_err(|_| CodecError::malformed("invalid Creo datum-tag identity"))?;
                        ctx.charge_entities(1, "Creo datum tag")?;
                        let index = ir.model.pmi.len();
                        insert_unique(&mut datum_indices, tag.identification.clone(), index);
                        ir.model.pmi.push(PmiAnnotation {
                            unstated: None,
                            id: id.clone(),
                            name: None,
                            visible: None,
                            targets: target.iter().cloned().map(Into::into).collect(),
                            definition: PmiDefinition::Datum {
                                identification: cadmpeg_core::text::NonBlankString::new(
                                    tag.identification.clone(),
                                ),
                            },
                            native_ref: None,
                            native_options: NativeOptions::new(),
                            source_settings: NativeOptions::new(),
                        });
                        id
                    };
                    let use_ = (tag_name, id.clone());
                    if tag.definition_slot.is_some() {
                        definition_slot_joins.push(use_.clone());
                    }
                    if join == DatumJoin::Separate {
                        unresolved_label_joins.push(use_.clone());
                    }
                    target_uses.of(&selected).push(use_);
                    super::super::native::annotate(
                        annotations,
                        &id,
                        name,
                        cadmpeg_core::decode::u64_from_index(tag.source_offset),
                        "datum tag",
                        Exactness::Inferred,
                    )?;
                    if tag.unread_additional_text {
                        losses.push(CreoLossCode::PmiRecordUnresolved.note(format!(
                            "Datum tag {} at {name}:{} has unread additional text.",
                            tag.identification, tag.source_offset
                        )));
                    }
                    if let Some((text, text_offset)) = &tag.additional_text {
                        let text_id = PmiId::try_from(format!("{}:additional-text", id.as_str()))
                            .map_err(|_| {
                            CodecError::malformed("invalid Creo datum text identity")
                        })?;
                        ctx.charge_entities(1, "Creo datum additional text")?;
                        super::super::native::annotate(
                            annotations,
                            &text_id,
                            name,
                            cadmpeg_core::decode::u64_from_index(*text_offset),
                            "datum additional text",
                            Exactness::Derived,
                        )?;
                        ir.model.pmi.push(PmiAnnotation::new(
                            text_id,
                            target.iter().cloned().map(Into::into).collect(),
                            PmiDefinition::Presentation(cadmpeg_ir::pmi::Presentation::new(
                                Some(text.clone()),
                                None,
                                vec![id.clone()],
                            )),
                        ));
                    }
                    decoded_tags = decoded_tags
                        .checked_add(1)
                        .ok_or_else(|| CodecError::malformed("Creo datum-tag count overflow"))?;
                }
            }
        }
    }
    if decoded_tags != 0 {
        losses.push(CreoLossCode::PmiDatumTagBoundaryAssumed.note(format!(
            "{decoded_tags} datum-tag row(s) use a class-qualified prototype boundary."
        )));
    }
    losses.extend(tag_notes(
        CreoLossCode::PmiDatumDefinitionSlotAssumed,
        "The definition slots of these datum tags use a candidate class-bounded row sequence",
        &definition_slot_joins,
    ));
    losses.extend(target_uses.notes());
    losses.extend(tag_notes(
        CreoLossCode::PmiDatumTargetUnresolved,
        "The labels of these datum tags are ambiguous",
        &unresolved_label_joins,
    ));
    ir.model.pmi.sort_unstable_by(|a, b| a.id.cmp(&b.id));
    Ok(())
}

#[derive(Debug, Clone, PartialEq)]
enum DatumTarget {
    Unresolved,
    Surface(PmiTarget),
    Dimension(Vec<PmiTarget>),
}

impl DatumTarget {
    fn faces(&self) -> Vec<PmiTarget> {
        match self {
            Self::Unresolved => Vec::new(),
            Self::Surface(face) => vec![face.clone()],
            Self::Dimension(faces) => faces.clone(),
        }
    }
}

fn datum_target(
    tag: &DatumTagIdentity,
    index: &TargetIndex<'_>,
    dimension_targets: &BTreeMap<u32, Vec<PmiTarget>>,
    losses: &mut Vec<LossNote>,
) -> DatumTarget {
    let (Some(attachment), Some(definition), Some(_)) =
        (tag.attachment, tag.definition_id, tag.definition_slot)
    else {
        return DatumTarget::Unresolved;
    };
    match attachment.reference_type {
        SURFACE_ATTACHMENT => {
            let (face, note) = attached_face(index, attachment.id, || {
                format!("Datum definition {definition}")
            });
            losses.extend(note);
            face.map_or(DatumTarget::Unresolved, DatumTarget::Surface)
        }
        DIMENSION_LEADER => match dimension_targets.get(&attachment.id) {
            Some(faces) if !faces.is_empty() => DatumTarget::Dimension(faces.clone()),
            _ => DatumTarget::Unresolved,
        },
        _ => DatumTarget::Unresolved,
    }
}

/// A datum tag in the words of the source, and its record.
type NamedTag = (String, PmiId);

fn tag_notes<'a>(
    code: CreoLossCode,
    text: &'a str,
    tags: &'a [NamedTag],
) -> impl Iterator<Item = LossNote> + 'a {
    tags.iter()
        .map(move |(tag, id)| code.note(format!("{text}: {tag}")).with_entity(id.as_str()))
}

/// The datum tags by the way in which their target was found.
#[derive(Debug, Default)]
struct TargetUses {
    surface: Vec<NamedTag>,
    dimension: Vec<NamedTag>,
    unresolved: Vec<NamedTag>,
}

impl TargetUses {
    fn of(&mut self, target: &DatumTarget) -> &mut Vec<NamedTag> {
        match target {
            DatumTarget::Unresolved => &mut self.unresolved,
            DatumTarget::Surface(_) => &mut self.surface,
            DatumTarget::Dimension(_) => &mut self.dimension,
        }
    }

    fn notes(&self) -> Vec<LossNote> {
        [
            (
                CreoLossCode::PmiDatumTargetInferred,
                "The leaders of these datum tags are attached to a dimension and use its targets",
                &self.dimension,
            ),
            (
                CreoLossCode::PmiDatumTargetInferred,
                "The leaders of these datum tags use uniquely bounded surfaces as datum-feature \
                 targets",
                &self.surface,
            ),
            (
                CreoLossCode::PmiDatumTargetUnresolved,
                "Decoded datum tags have unresolved targets",
                &self.unresolved,
            ),
        ]
        .into_iter()
        .flat_map(|(code, text, tags)| tag_notes(code, text, tags))
        .collect()
    }
}
