// SPDX-License-Identifier: Apache-2.0
//! Component occurrences from the `NeuAsmSld` component table or the legacy
//! component features
//! ([spec §9](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/creo_prt.md#9-assembly-component-table)).

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::{u64_from_index, ArenaClass, DecodeContext};
use cadmpeg_core::CodecError;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::{OccurrenceId, ProductDefinitionId};
use cadmpeg_ir::products::{Occurrence, ProductDefinition, ProductDefinitionKind, Storage};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::unknown::part::{Cause, DecodeParts, GivenUpPart, GivenUpRecord, Part};
use cadmpeg_ir::ExternalDocument;
use cadmpeg_ir::{AnnotationBuilder, Exactness};

use crate::assembly::{Components, Member, MemberKind, MemberTable, MemberTableStop, RowFault};
use crate::container::ContainerScan;
use crate::loss::CreoLossCode;

use super::native::annotate;
use super::source_carriers::SourceUnitCarriers;

pub(super) fn declares_assembly(version_line: &str) -> bool {
    version_line.split_ascii_whitespace().nth(1) == Some("ASSEMBLY")
}

pub(in crate::decode) fn member_occurrence_key(
    identifiers: &mut BTreeSet<u32>,
    member: &Member,
) -> String {
    if identifiers.insert(member.id) {
        format!("member-{}", member.id)
    } else {
        format!("member-{}@{}", member.id, member.offset)
    }
}

pub(super) fn transfer_assembly_members(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan,
    ir: &mut CadIr,
    annotations: &mut AnnotationBuilder,
    transfer_losses: &mut Vec<LossNote>,
    source_carriers: &SourceUnitCarriers,
) -> Result<(), CodecError> {
    let Some(components) = scan.assembly.as_ref() else {
        if declares_assembly(&scan.framing.version_line) && member_sections(scan)?.is_empty() {
            transfer_losses.push(CreoLossCode::AssemblyMemberTableUnread.note(
                "the header declares an assembly, but the file holds neither a NeuAsmSld component \
                 table nor a legacy feature list; no component occurrence transferred",
            ));
        }
        return Ok(());
    };
    match components {
        Components::Table(table) => record_table_stop(scan, table, transfer_losses)?,
        Components::Features(features) => {
            transfer_losses.extend(features.unread.iter().map(|component| {
                CreoLossCode::AssemblyMemberTableUnread.note(format!(
                    "component feature at offset {}: {}; its occurrence does not transfer",
                    component.offset, component.reason
                ))
            }));
        }
    }
    let root = super::root_definition(ctx, ir)?.id.clone();
    let mut external_documents = BTreeMap::<String, ProductDefinitionId>::new();
    let mut definitions = Vec::new();
    let mut owned = Vec::new();
    let mut unresolved_placements = Vec::new();
    let mut unresolved_references = Vec::new();
    let mut configured_occurrences = Vec::new();
    let mut placed = 0_usize;
    let mut unplaced = Vec::new();
    let mut identifiers = BTreeSet::new();
    for member in components.members() {
        let key = member_occurrence_key(&mut identifiers, member);
        let id = crate::identity::compose_checked::<OccurrenceId>(
            &crate::identity::MODEL_OCCURRENCE,
            &key,
        )?;
        let transform = match &member.frame {
            Some(frame) => {
                let Some(transform) = member_transform(frame) else {
                    unresolved_placements.push(id);
                    continue;
                };
                placed = placed
                    .checked_add(1)
                    .ok_or_else(|| CodecError::malformed("Creo assembly member count overflow"))?;
                Some(transform)
            }
            None => {
                unplaced.push(id.as_str().to_owned());
                None
            }
        };
        let document = member_document(member);
        let prototype = match document
            .as_ref()
            .and_then(|path| external_documents.get(path))
        {
            Some(definition) => definition.clone(),
            None => {
                let definition = crate::identity::compose_checked::<ProductDefinitionId>(
                    &crate::identity::MODEL_PRODUCT_DEFINITION,
                    &key,
                )?;
                ctx.charge_entities(1, "admit Creo assembly member definitions")?;
                let mut external = ProductDefinition::new(
                    definition.clone(),
                    Storage::External(ExternalDocument::default().with_object(&member.name)),
                );
                external.source_name = Some(member.name.clone());
                external.kind = match member.kind {
                    MemberKind::Assembly => Some(ProductDefinitionKind::Assembly),
                    MemberKind::Part => Some(ProductDefinitionKind::Part),
                    MemberKind::Other(_) => None,
                };
                if document.is_none() {
                    external.unstated = Some(cadmpeg_ir::topology::Unstated::Members);
                }
                definitions.push(external);
                if let Some(path) = &document {
                    external_documents.insert(path.clone(), definition.clone());
                }
                definition
            }
        };
        if document.is_none() {
            unresolved_references.push(id.to_string());
        }
        annotate(
            annotations,
            &id,
            super::coverage::source_section_ref(scan, member.offset),
            u64_from_index(member.offset),
            "assembly_member",
            Exactness::Derived,
        )?;
        ctx.charge_entities(1, "admit Creo assembly member occurrences")?;
        if member.config_name.is_some() {
            configured_occurrences.push(id.to_string());
        }
        let mut occurrence = Occurrence::new(id.clone(), prototype, transform);
        occurrence.suppressed = member.suppressed;
        occurrence.name = Some(member.name.clone());
        source_carriers.admit_occurrence(ir, occurrence)?;
        owned.push(id);
    }
    ir.model.product_definitions.extend(definitions);
    if let Some(root) = ir
        .model
        .product_definitions
        .iter_mut()
        .find(|row| row.id == root)
    {
        root.occurrences.extend(owned);
    }
    let external_documents = external_documents.into_keys().collect::<Vec<_>>();
    transfer_losses.extend(CreoLossCode::AssemblyComponentsExternal.notes_naming(
        "Component occurrences reference external model files, which are not opened",
        &external_documents,
    ));
    if components.table().is_some() {
        transfer_losses.extend(CreoLossCode::AssemblyConfigurationNameAssumed.notes_naming(
            "The ConfigName attribute of these component occurrences is read as the family-table \
                 configuration name of the prototype",
            &configured_occurrences,
        ));
    }
    transfer_losses.extend(unresolved_placements.iter().map(|occurrence| {
        GivenUpRecord::new(
            occurrence,
            Cause::Unreadable,
            "the component row stores a frame that is not a rigid placement; the \
             occurrence does not transfer",
        )
        .loss()
    }));
    transfer_losses.extend(
        CreoLossCode::AssemblyMemberReferenceUnresolved.notes_naming(
            "These component occurrences have unresolved prototypes because their row has an \
             unrecognized type or a family name that differs from the model name",
            &unresolved_references,
        ),
    );
    transfer_losses.extend(CreoLossCode::AssemblyMemberTableUnread.notes_naming(
        "Component features with a placed_flag other than 1 state no placement that the decoder \
         reads; without a placement",
        &unplaced,
    ));
    if placed > 0 {
        transfer_losses.push(
            CreoLossCode::AssemblyConstraintsNotTransferred.note(format!(
                "component placement constraints are not decoded; {placed} occurrence(s) carry \
             their stored placements"
            )),
        );
    }
    Ok(())
}

fn record_table_stop(
    scan: &ContainerScan,
    table: &MemberTable,
    transfer_losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let Some(stop) = &table.stop else {
        return Ok(());
    };
    if rows_given_up(scan, table, stop)? {
        return Ok(());
    }
    let code = match stop.row {
        None | Some(RowFault::Broken) => CreoLossCode::AssemblyMemberTableIncomplete,
        Some(RowFault::Unread) => CreoLossCode::AssemblyMemberTableUnread,
    };
    transfer_losses.push(code.note(table_stop(table, stop)));
    Ok(())
}

fn table_stop(table: &MemberTable, stop: &MemberTableStop) -> String {
    format!(
        "component table at offset {} declares {} row(s); {} row(s) decoded before offset {}: {}",
        table.offset,
        table.declared,
        table.members.len(),
        stop.offset,
        stop.reason
    )
}

type MemberSection<'a> = (usize, Vec<usize>, &'a [u8], usize);

fn member_sections<'a>(scan: &'a ContainerScan<'_>) -> Result<Vec<MemberSection<'a>>, CodecError> {
    let mut sections = Vec::new();
    for section in &scan.framing.sections {
        if section.name() != "NeuAsmSld" {
            continue;
        }
        let Some(region) = crate::container::section_region(&scan.framing.data, section) else {
            continue;
        };
        let fields = crate::assembly::member_fields(region).collect::<Vec<_>>();
        let Some(&relative) = fields.first() else {
            continue;
        };
        let first = section
            .offset()
            .checked_add(relative)
            .ok_or_else(|| CodecError::malformed("Creo assembly section offset overflow"))?;
        sections.push((first, fields, region, section.end()));
    }
    Ok(sections)
}

fn rows_given_up(
    scan: &ContainerScan,
    table: &MemberTable,
    stop: &MemberTableStop,
) -> Result<bool, CodecError> {
    if stop.row.is_none() {
        return Ok(false);
    }
    Ok(member_sections(scan)?
        .into_iter()
        .any(|(field, _, _, end)| field == table.offset && stop.offset < end))
}

pub(super) fn give_up_unread_tables(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan,
) -> Result<Vec<GivenUpPart>, CodecError> {
    let transferred = scan.assembly.as_ref().and_then(Components::table);
    let mut given_up = Vec::new();
    for (field, fields, region, end) in member_sections(scan)? {
        let (kind, offset, cause, why) = match transferred.filter(|table| table.offset == field) {
            Some(table) => {
                let Some(stop) = table.stop.as_ref() else {
                    continue;
                };
                if !rows_given_up(scan, table, stop)? {
                    continue;
                }
                (
                    "component-rows",
                    stop.offset,
                    match stop.row {
                        Some(RowFault::Unread) => Cause::Undecoded,
                        _ => Cause::Unreadable,
                    },
                    table_stop(table, stop),
                )
            }
            None => (
                "component-table",
                field,
                Cause::Undecoded,
                format!(
                    "{}: {}",
                    CreoLossCode::AssemblyMemberTableUnread.kind(),
                    if fields.len() > 1 {
                        "the section holds more than one members field"
                    } else if crate::assembly::member_table(region).is_some() {
                        "another NeuAsmSld section also holds a component table"
                    } else {
                        "the members field header is not the table array form the reader reads"
                    }
                ),
            ),
        };
        let Some(bytes) = scan.framing.data.get(offset..end) else {
            continue;
        };
        let part = Part::at(
            "creo",
            kind,
            u64_from_index(offset),
            bytes,
            [ArenaClass::Model],
        );
        given_up.push(ctx.give_up_part(part, cause, cause.error(why))?);
    }
    Ok(given_up)
}

fn member_document(member: &Member) -> Option<String> {
    let kind = member.kind.extension()?;
    (member.name == member.family_name).then(|| format!("{}.{kind}", member.name))
}

const EPS_COMPONENT_FRAME: f64 = 1.0e-9;

fn member_transform(frame: &[f64; 12]) -> Option<Transform> {
    let [x0, x1, x2, y0, y1, y2, z0, z1, z2, o0, o1, o2] = *frame;
    let transform = Transform::affine([[x0, y0, z0, o0], [x1, y1, z1, o1], [x2, y2, z2, o2]])?;
    transform
        .rigid_mirrored(EPS_COMPONENT_FRAME)
        .is_some()
        .then_some(transform)
}
