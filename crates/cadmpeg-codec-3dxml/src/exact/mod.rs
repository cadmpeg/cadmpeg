// SPDX-License-Identifier: Apache-2.0
//! Exact geometry of an export with authoring data.
//!
//! Such an export stores the authored documents of its representations in a
//! briefcase member. A `CATPart` document of the briefcase is decoded by the
//! part decoder and placed under the product definition whose representation
//! has the same external identifier as the document's component.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

mod attach;
mod briefcase;
mod tables;

use std::collections::BTreeMap;

use cadmpeg_core::decode::{u64_from_index, DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::{DecodeBody, Decoded};
use cadmpeg_ir::math::Aabb3;
use cadmpeg_ir::SourceFidelity;

use crate::container::has_extension;
use crate::loss::ThreeDxmlLossCode;
use crate::package::{ArchiveMemberCounts, Package, Sink};
use crate::xml_util::increment_u64;

/// Decodes one `CATPart` document within the decode session of the package
/// that holds it.
pub type PartDecoder = fn(&DecodeContext<'_>, View<'_>) -> Result<Decoded, CodecError>;

const PART_KIND: &str = "CATPart";
const EXTERNAL_ID: &str = "PLM_ExternalID";
const TABLE_STREAM: &str = "Section1";

/// The exact geometry that one definition received.
#[derive(Default)]
pub(super) struct Placed {
    bodies: Vec<cadmpeg_ir::ids::BodyId>,
    vertices: Option<Aabb3>,
}

/// Decodes the parts of the briefcases into `sink`, and returns the report of
/// each decoded part under its name.
pub(crate) fn lower(
    ctx: &DecodeContext<'_>,
    package: &Package<'_, '_>,
    sink: &mut Sink<'_>,
    fidelity: &mut SourceFidelity,
    parts: Option<PartDecoder>,
) -> Result<Vec<(String, DecodeBody)>, CodecError> {
    report_authored_members(package, sink);
    let mut reports = Vec::new();
    let Some(snapshot) = package.snapshot else {
        return Ok(reports);
    };
    let owners = representation_owners(package);
    let mut placed: BTreeMap<usize, Placed> = BTreeMap::new();
    let mut ordinal = 0_u64;

    for entry in snapshot.entries() {
        if entry.is_folder() || !has_extension(&entry.name, "PLMBriefcase") {
            continue;
        }
        let member = &entry.name;
        let opened = match ctx.run_part(|| snapshot.open(ctx, member))? {
            Ok(view) => view,
            Err(error) => {
                sink.losses
                    .push(ThreeDxmlLossCode::AuthoredBrepOpaque.note(format!(
                        "briefcase `{member}` could not be expanded: {error}"
                    )));
                continue;
            }
        };
        let Some(directory) = briefcase::read_directory(ctx, opened)? else {
            sink.losses.push(ThreeDxmlLossCode::AuthoredBrepOpaque.note(format!(
                "briefcase `{member}` is not a `V5_CFV4` container; its authored documents are not decoded"
            )));
            continue;
        };

        let mut tables = tables::Tables::default();
        let mut unread_tables = 0_u64;
        for stream in directory
            .streams
            .iter()
            .filter(|stream| stream.name == TABLE_STREAM)
        {
            match ctx.run_part(|| {
                stream
                    .document(ctx)
                    .and_then(|document| tables.read(ctx, document.window()))
            })? {
                Ok(()) => {}
                Err(_) => increment_u64(&mut unread_tables),
            }
        }
        if unread_tables > 0 || directory.unplaced > 0 || tables.entries.is_empty() {
            sink.losses.push(ThreeDxmlLossCode::BriefcaseStreamNotRead.note(format!(
                "briefcase `{member}`: {unread_tables} table(s) unreadable, {} stream(s) with an unsupported extent list, {} document entries listed",
                directory.unplaced,
                tables.entries.len()
            )));
        }

        let mut streams_by_name: BTreeMap<&str, &briefcase::Stream<'_>> = BTreeMap::new();
        for stream in &directory.streams {
            streams_by_name
                .entry(stream.name.as_str())
                .or_insert(stream);
        }
        let mut unread_kinds: BTreeMap<&str, u64> = BTreeMap::new();
        let mut undecoded = 0_u64;
        for listed in &tables.entries {
            if listed.kind != PART_KIND {
                increment_u64(unread_kinds.entry(listed.kind.as_str()).or_default());
                continue;
            }
            let component = tables.components.get(&listed.component);
            let external = component.and_then(|component| component.external_id.as_deref());
            let name = component
                .and_then(|component| component.name.as_deref())
                .or(external)
                .unwrap_or(&listed.file);
            let Some(&owner) = external.and_then(|external| owners.get(external)) else {
                sink.losses.push(ThreeDxmlLossCode::AuthoredBrepOpaque.note(format!(
                    "`{name}`: the stored CATPart belongs to no representation of the product document and is not decoded"
                )));
                continue;
            };
            let Some(decoder) = parts else {
                increment_u64(&mut undecoded);
                continue;
            };
            let Some(&stream) = streams_by_name.get(listed.file.as_str()) else {
                sink.losses
                    .push(ThreeDxmlLossCode::AuthoredBrepOpaque.note(format!(
                        "`{name}`: the briefcase lists a CATPart in `{}` and holds no such stream",
                        listed.file
                    )));
                continue;
            };
            let part = match ctx.run_part(|| {
                stream
                    .document(ctx)
                    .and_then(|document| decoder(ctx, document))
            })? {
                Ok(part) => part,
                Err(error) => {
                    sink.losses
                        .push(ThreeDxmlLossCode::AuthoredBrepOpaque.note(format!(
                            "`{name}`: the stored CATPart was not decoded: {error}"
                        )));
                    continue;
                }
            };
            increment_u64(&mut ordinal);
            let attached = attach::attach(
                ctx,
                sink.ir,
                fidelity,
                part,
                owner,
                &format!("part{ordinal}"),
            )?;
            if !attached.bodies.is_empty() {
                let definition = placed.entry(owner).or_default();
                definition.bodies.extend(attached.bodies);
                definition.vertices = Some(
                    definition
                        .vertices
                        .unwrap_or(Aabb3::EMPTY)
                        .union(attached.vertices),
                );
            }
            reports.push((name.to_owned(), attached.report));
        }
        if undecoded > 0 {
            sink.losses.push(ThreeDxmlLossCode::AuthoredBrepOpaque.note(format!(
                "{undecoded} stored CATPart document(s) are not decoded: this build has no CATIA reader"
            )));
        }
        if !unread_kinds.is_empty() {
            let kinds: Vec<String> = unread_kinds
                .iter()
                .map(|(kind, count)| format!("{count} {kind}"))
                .collect();
            sink.losses
                .push(ThreeDxmlLossCode::BriefcaseStreamNotRead.note(format!(
                    "briefcase documents that are not read: {}",
                    kinds.join(", ")
                )));
        }
    }

    let disagreeing = attach::bind_display_meshes(sink.ir, &placed);
    if disagreeing > 0 {
        sink.losses.push(ThreeDxmlLossCode::ExactMeshDisagrees.note(format!(
            "in {disagreeing} definition(s) the exact vertices lie outside the bounds of the stored mesh; the mesh stays a separate shape"
        )));
    }
    Ok(reports)
}

/// The definition that instances each representation, by the external
/// identifier of the representation.
fn representation_owners<'p>(package: &Package<'p, '_>) -> BTreeMap<&'p str, usize> {
    let inventory = package.inventory;
    let external: BTreeMap<&str, &str> = inventory
        .rep_refs
        .iter()
        .filter_map(|rep| {
            let (_, id) = rep
                .attributes
                .iter()
                .find(|(name, _)| name == EXTERNAL_ID)?;
            Some((rep.id.as_str(), id.as_str()))
        })
        .collect();
    let mut owners = BTreeMap::new();
    for instance in &inventory.rep_instances {
        let (Some(owner), Some(rep)) = (&instance.aggregated_by, &instance.instance_of) else {
            continue;
        };
        if let (Some(&definition), Some(&id)) = (
            package.graph.def_index_by_xml_id.get(owner),
            external.get(rep.as_str()),
        ) {
            owners.entry(id).or_insert(definition);
        }
    }
    owners
}

/// Reports the CATIA documents that the archive holds as members of their own.
fn report_authored_members(package: &Package<'_, '_>, sink: &mut Sink<'_>) {
    let members = package
        .counts
        .map_or(0, ArchiveMemberCounts::authored_payload_count);
    let declarations = u64_from_index(
        package
            .inventory
            .rep_refs
            .iter()
            .filter(|rep| rep.is_authored)
            .count(),
    );
    if members > 0 || declarations > 0 {
        sink.losses.push(ThreeDxmlLossCode::AuthoredBrepOpaque.note(format!(
            "authored CATIA B-rep and feature data ({declarations} authored representation declaration(s), {members} authored archive payload member(s)) are opaque and not decoded into neutral geometry"
        )));
    }
}

#[cfg(test)]
mod tests;
