// SPDX-License-Identifier: Apache-2.0
//! Tessellated representations, material documents and texture pictures.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_container::{ArchiveSnapshot, ZipCompression};
use cadmpeg_core::decode::{u64_from_index, DecodeContext};
use cadmpeg_core::CodecError;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::CadIr;

use crate::container::{self, MemberIndex, MAX_AUX_XML_BYTES, MAX_REP_XML_BYTES};
use crate::loss::ThreeDxmlLossCode;
use crate::materials::{CatalogArchive, MaterialCatalog, MaterialSections, MaterialStats};
use crate::package::{Meshes, Package, Sink, TessellationStats};
use crate::tessellation::{self, ParsedXmlRep};
use crate::xml::{self, ModelInventory, RepRefRecord};
use crate::xml_util::{increment_u64, UniqueKeys};
use lower::Lowering;

pub(crate) mod connection;
pub(crate) mod lower;

// resource-cap: MAX_DECODED_XML_REPS = 4
const MAX_DECODED_XML_REPS: usize = 4096;

// resource-cap: MAX_AUX_XML_DOCS = 4
const MAX_AUX_XML_DOCS: usize = 64;

/// Lowers the tessellated representations and loads the material documents.
pub(crate) fn lower(
    ctx: &DecodeContext<'_>,
    package: &Package<'_, '_>,
    inline_bytes_used: &mut usize,
    sink: &mut Sink<'_>,
) -> Result<Meshes, CodecError> {
    let mut meshes = Meshes::default();
    // The materials come first: the surfaces of the representations name them.
    meshes.catalog = load_material_catalog(
        ctx,
        package
            .snapshot
            .map(|snapshot| (snapshot, package.member_index, package.root_member)),
        package.inventory,
        inline_bytes_used,
        sink.ir,
        &mut meshes.materials,
        sink.losses,
    )?;
    let mut lowering = Lowering::new(&meshes.catalog, &mut meshes.materials);
    meshes.representations = lower_representations(ctx, package, &mut lowering, sink)?;
    // Opaque material domains stay reported even when every other domain resolves.
    if !meshes.catalog.opaque_domain_ids.is_empty() {
        meshes.materials.has_opaque_material_payload = true;
    }
    Ok(meshes)
}

fn lower_representations(
    ctx: &DecodeContext<'_>,
    package: &Package<'_, '_>,
    lowering: &mut Lowering<'_>,
    sink: &mut Sink<'_>,
) -> Result<TessellationStats, CodecError> {
    let Package {
        snapshot,
        member_index,
        inventory,
        graph,
        ..
    } = *package;
    let mut stats = TessellationStats::default();
    let Some(root_def_idx) = graph.root_def_index else {
        // Standalone XML with inline XMLRepresentation and no ProductStructure:
        // skip attaching meshes unless a product definition owns them.
        return Ok(stats);
    };
    let mut keys = UniqueKeys::default();
    let mut decoded_rep_ids: BTreeSet<&str> = BTreeSet::new();

    let rep_by_id: BTreeMap<&str, &RepRefRecord> = inventory
        .rep_refs
        .iter()
        .map(|rep| (rep.id.as_str(), rep))
        .collect();

    // Group rep references by owning ProductDefinition index, skipping repeated
    // assignments of the same representation to the same definition.
    let mut rep_assignments: Vec<(usize, &RepRefRecord)> = Vec::new();
    let mut owners_by_rep_id: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
    let mut seen_assignments: BTreeSet<(usize, &str)> = BTreeSet::new();
    for inst_rep in &inventory.rep_instances {
        let (Some(owner_xml), Some(rep_xml)) = (
            inst_rep.aggregated_by.as_deref(),
            inst_rep.instance_of.as_deref(),
        ) else {
            continue;
        };
        let (Some(&def_idx), Some(&rep)) = (
            graph.def_index_by_xml_id.get(owner_xml),
            rep_by_id.get(rep_xml),
        ) else {
            continue;
        };
        if seen_assignments.insert((def_idx, rep.id.as_str())) {
            owners_by_rep_id
                .entry(rep.id.as_str())
                .or_default()
                .push(def_idx);
            rep_assignments.push((def_idx, rep));
        }
    }

    // Track parsed XML reps by lowercased archive member name so shared .3DRep
    // members are expanded and parsed at most once.
    let mut parsed_cache: BTreeMap<String, Option<ParsedXmlRep>> = BTreeMap::new();
    let mut decoded_count: usize = 0;

    // 1. Lower inline <XMLRepresentation> elements first.
    for (inline_idx, inline_rep) in inventory.inline_xml_reps.iter().enumerate() {
        if decoded_count >= MAX_DECODED_XML_REPS {
            sink.losses.push(
                ThreeDxmlLossCode::TessellationInvalid
                    .note("XML representation decode count cap reached"),
            );
            break;
        }
        let Some(next) = decoded_count.checked_add(1) else {
            break;
        };
        decoded_count = next;

        let owners = inline_rep
            .owner_rep_id
            .as_deref()
            .and_then(|rid| owners_by_rep_id.get(rid))
            .map(Vec::as_slice)
            .filter(|list| !list.is_empty())
            .unwrap_or(std::slice::from_ref(&root_def_idx));
        let label = inline_rep
            .owner_rep_id
            .as_deref()
            .unwrap_or("inline_xml_rep");
        if let Some(parsed) =
            tessellation::parse_xml_rep_str(ctx, &inline_rep.xml, label, sink.losses)?
        {
            let resolved = !parsed.is_empty() || !parsed.had_errors;
            let had_errors = parsed.had_errors;
            let mut remaining = Some(parsed);
            let owner_count = owners.len();
            for (pos, &owner_idx) in owners.iter().enumerate() {
                let is_last = pos.checked_add(1) == Some(owner_count);
                let payload = if is_last {
                    remaining.take()
                } else {
                    remaining.clone()
                };
                let Some(payload) = payload else {
                    break;
                };
                let key = match inline_rep.owner_rep_id.as_deref() {
                    Some(id) => keys.take(&rep_key_stem(id, inline_idx), '.'),
                    None => format!("inline{inline_idx}"),
                };
                attach(ctx, lowering, payload, owner_idx, &key, sink)?;
            }
            if let Some(rid) = inline_rep.owner_rep_id.as_deref() {
                if resolved && decoded_rep_ids.insert(rid) {
                    increment_u64(&mut stats.decoded_rep_decls);
                } else if had_errors {
                    increment_u64(&mut stats.missing_or_failed_xml_reps);
                }
            } else if had_errors {
                increment_u64(&mut stats.missing_or_failed_xml_reps);
            }
        } else {
            increment_u64(&mut stats.missing_or_failed_xml_reps);
        }
    }

    // 2. Lower archive-referenced XML tessellated .3DRep members.
    let Some(snapshot) = snapshot else {
        return Ok(stats);
    };

    let inline_rep_ids: BTreeSet<&str> = inventory
        .inline_xml_reps
        .iter()
        .filter_map(|item| item.owner_rep_id.as_deref())
        .collect();

    // Resolve each candidate member once so `uses` and `parsed_cache` share
    // the canonical archive member key.
    let mut resolved_assignments: Vec<(usize, usize, &RepRefRecord, bool, String, String)> =
        Vec::new();
    let mut uses: BTreeMap<String, usize> = BTreeMap::new();
    for (assign_idx, (def_idx, rep)) in rep_assignments.into_iter().enumerate() {
        if inline_rep_ids.contains(rep.id.as_str()) {
            continue;
        }
        let is_declared_xml_tess = rep
            .format
            .as_deref()
            .is_some_and(xml::is_xml_tessellated_format);
        if rep
            .format
            .as_deref()
            .is_some_and(xml::is_binary_tessellation_format)
            || rep.is_authored
        {
            continue;
        }
        let Some(target) = rep.associated_file.as_deref() else {
            continue;
        };
        if !is_declared_xml_tess && !container::has_extension(target, "3drep") {
            continue;
        }
        let Some(entry) = container::resolve_member_name_indexed(snapshot, member_index, target)
        else {
            if is_declared_xml_tess {
                increment_u64(&mut stats.missing_or_failed_xml_reps);
                sink.losses
                    .push(ThreeDxmlLossCode::TessellationInvalid.note(format!(
                    "referenced tessellated representation `{target}` is missing from the archive"
                )));
            }
            continue;
        };
        let cache_key = entry.name.clone();
        let entry_name = entry.name.clone();
        let count = uses.entry(cache_key.clone()).or_default();
        if let Some(next) = count.checked_add(1) {
            *count = next;
        }
        resolved_assignments.push((
            assign_idx,
            def_idx,
            rep,
            is_declared_xml_tess,
            entry_name,
            cache_key,
        ));
    }

    for (assign_idx, def_idx, rep, is_declared_xml_tess, entry_name, cache_key) in
        resolved_assignments
    {
        let last_use = uses.get_mut(&cache_key).is_some_and(|count| {
            if let Some(next) = count.checked_sub(1) {
                *count = next;
            }
            *count == 0
        });
        if decoded_count >= MAX_DECODED_XML_REPS {
            sink.losses.push(
                ThreeDxmlLossCode::TessellationInvalid
                    .note("XML representation decode count cap reached"),
            );
            increment_u64(&mut stats.missing_or_failed_xml_reps);
            continue;
        }
        if !parsed_cache.contains_key(&cache_key) {
            let parsed = read_and_parse_xml_rep_member(
                ctx,
                snapshot,
                &entry_name,
                is_declared_xml_tess,
                sink.losses,
            )?;
            parsed_cache.insert(cache_key.clone(), parsed);
        }
        let parsed = if last_use {
            parsed_cache.remove(&cache_key).flatten()
        } else {
            parsed_cache.get(&cache_key).cloned().flatten()
        };
        if let Some(parsed) = parsed {
            let Some(next) = decoded_count.checked_add(1) else {
                break;
            };
            decoded_count = next;
            let resolved = !parsed.is_empty() || !parsed.had_errors;
            let key = keys.take(&rep_key_stem(&rep.id, assign_idx), '.');
            attach(ctx, lowering, parsed, def_idx, &key, sink)?;
            if resolved {
                if decoded_rep_ids.insert(rep.id.as_str()) {
                    increment_u64(&mut stats.decoded_rep_decls);
                }
                stats.decoded_rep_members.insert(cache_key);
            } else {
                increment_u64(&mut stats.missing_or_failed_xml_reps);
            }
        } else if is_declared_xml_tess {
            increment_u64(&mut stats.missing_or_failed_xml_reps);
        }
    }

    Ok(stats)
}

fn rep_key_stem(id: &str, ordinal: usize) -> String {
    let plain = !id.is_empty()
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-');
    if plain {
        format!("rep{id}")
    } else {
        format!("r{ordinal}")
    }
}

fn attach(
    ctx: &DecodeContext<'_>,
    lowering: &mut Lowering<'_>,
    parsed: ParsedXmlRep,
    definition: usize,
    key: &str,
    sink: &mut Sink<'_>,
) -> Result<(), CodecError> {
    let Some(owner) = sink
        .ir
        .model
        .product_definitions
        .get(definition)
        .map(|definition| definition.id.clone())
    else {
        return Ok(());
    };
    let mut bodies = Vec::new();
    lowering.lower(ctx, parsed, &owner, key, &mut bodies, sink)?;
    if let Some(definition) = sink.ir.model.product_definitions.get_mut(definition) {
        definition.bodies.extend(bodies);
    }
    Ok(())
}

fn read_and_parse_xml_rep_member(
    ctx: &DecodeContext<'_>,
    snapshot: &ArchiveSnapshot<'_>,
    member_name: &str,
    required_xml: bool,
    losses: &mut Vec<LossNote>,
) -> Result<Option<ParsedXmlRep>, CodecError> {
    let Some(entry) = snapshot.entry(member_name) else {
        return Ok(None);
    };
    if entry.encrypted
        || entry.uncompressed_size > MAX_REP_XML_BYTES
        || !matches!(
            entry.compression,
            ZipCompression::Stored | ZipCompression::Deflate | ZipCompression::Zstd
        )
    {
        if required_xml {
            losses.push(ThreeDxmlLossCode::TessellationInvalid.note(format!(
                "`{member_name}` exceeds admission bounds or uses an unsupported compression method"
            )));
        }
        return Ok(None);
    }
    let view = match ctx.run_part(|| snapshot.open(ctx, member_name))? {
        Ok(view) => view,
        Err(error) => {
            if required_xml {
                losses.push(
                    ThreeDxmlLossCode::TessellationInvalid
                        .note(format!("`{member_name}` could not be expanded: {error}")),
                );
            }
            return Ok(None);
        }
    };
    let bytes = view.window();
    if u64_from_index(bytes.len()) > MAX_REP_XML_BYTES {
        if required_xml {
            losses.push(
                ThreeDxmlLossCode::TessellationInvalid
                    .note(format!("`{member_name}` exceeds admission bounds")),
            );
        }
        return Ok(None);
    }
    if !xml::looks_like_xml_rep_prefix(bytes) && !xml::looks_like_xml_doctype_prefix(bytes) {
        // Binary UVR/CGR payload stored under a .3DRep member.
        if required_xml {
            losses.push(ThreeDxmlLossCode::AuthoredTessellationOpaque.note(format!(
                "`{member_name}` is not an XML `<XMLRepresentation>` payload"
            )));
        }
        return Ok(None);
    }
    match ctx.run_part(|| tessellation::parse_xml_rep_bytes(ctx, bytes, member_name, losses))? {
        Ok(parsed) => Ok(parsed),
        Err(error) => {
            losses.push(
                ThreeDxmlLossCode::TessellationInvalid
                    .note(format!("`{member_name}` could not be parsed: {error}")),
            );
            Ok(None)
        }
    }
}

fn load_material_catalog(
    ctx: &DecodeContext<'_>,
    archive_ctx: Option<(&ArchiveSnapshot<'_>, Option<&MemberIndex>, Option<&str>)>,
    inventory: &ModelInventory,
    inline_bytes_used: &mut usize,
    ir: &mut CadIr,
    mat_stats: &mut MaterialStats,
    losses: &mut Vec<LossNote>,
) -> Result<MaterialCatalog, CodecError> {
    let mut catalog = MaterialCatalog::default();
    let archive = archive_ctx.map(|(snapshot, member_index, _)| CatalogArchive {
        snapshot,
        member_index,
    });
    let root_doc_key = archive_ctx
        .and_then(|(_, _, root)| root)
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();
    catalog.ingest_sections(
        ctx,
        archive,
        &root_doc_key,
        MaterialSections {
            material_refs: &inventory.material_refs,
            material_domains: &inventory.material_domains,
            material_domain_instances: &inventory.material_domain_instances,
            rep_images: &inventory.rep_images,
            rep_image_count: inventory.rep_image_count,
        },
        mat_stats,
        losses,
    )?;

    let Some((snapshot, member_index, root_member)) = archive_ctx else {
        return Ok(catalog);
    };
    let archive = CatalogArchive {
        snapshot,
        member_index,
    };

    let mut aux_targets: Vec<String> = Vec::new();
    let mut aux_seen: BTreeSet<String> = BTreeSet::new();
    if !root_doc_key.is_empty() {
        aux_seen.insert(root_doc_key);
    }
    let queue_target = |doc: &str, targets: &mut Vec<String>, seen: &mut BTreeSet<String>| {
        if seen.insert(doc.to_ascii_lowercase()) {
            targets.push(doc.to_owned());
        }
    };

    for sub_doc in &inventory.material_docs {
        aux_seen.insert(sub_doc.doc_key.clone());
        catalog.ingest_sections(
            ctx,
            Some(archive),
            &sub_doc.doc_key,
            MaterialSections {
                material_refs: &sub_doc.material_refs,
                material_domains: &sub_doc.material_domains,
                material_domain_instances: &sub_doc.material_domain_instances,
                rep_images: &sub_doc.rep_images,
                rep_image_count: sub_doc.rep_image_count,
            },
            mat_stats,
            losses,
        )?;
        for dom in &sub_doc.material_domains {
            for link in &dom.texture_links {
                if let Some(doc) = &link.document {
                    if container::has_extension(doc, "3dxml") {
                        queue_target(doc, &mut aux_targets, &mut aux_seen);
                    }
                }
            }
        }
    }

    for prop in &inventory.default_view_properties {
        if let Some(mat_ref) = &prop.material_ref {
            if let Some(doc) = &mat_ref.document {
                queue_target(doc, &mut aux_targets, &mut aux_seen);
            }
        }
    }
    for dom in &inventory.material_domains {
        for link in &dom.texture_links {
            if let Some(doc) = &link.document {
                if container::has_extension(doc, "3dxml") {
                    queue_target(doc, &mut aux_targets, &mut aux_seen);
                }
            }
        }
    }
    for default_name in ["CATMaterialRef.3dxml", "CATRepImage.3dxml"] {
        if container::resolve_member_name_indexed(snapshot, member_index, default_name).is_some() {
            queue_target(default_name, &mut aux_targets, &mut aux_seen);
        }
    }

    let mut loaded: usize = 0;
    let mut cursor: usize = 0;
    let mut aux_capped = false;
    while let Some(target) = aux_targets.get(cursor).cloned() {
        let Some(next_cursor) = cursor.checked_add(1) else {
            break;
        };
        cursor = next_cursor;
        if loaded >= MAX_AUX_XML_DOCS {
            aux_capped = true;
            break;
        }
        if root_member.is_some_and(|root| root.eq_ignore_ascii_case(&target)) {
            continue;
        }
        let Some(entry) = container::resolve_member_name_indexed(snapshot, member_index, &target)
        else {
            continue;
        };
        if entry.encrypted
            || entry.uncompressed_size > MAX_AUX_XML_BYTES
            || !matches!(
                entry.compression,
                ZipCompression::Stored | ZipCompression::Deflate | ZipCompression::Zstd
            )
        {
            mat_stats.has_opaque_material_payload = true;
            continue;
        }
        let entry_name = entry.name.clone();
        let outcome = ctx.run_part(|| {
            let view = snapshot.open(ctx, &entry_name)?;
            if u64_from_index(view.window().len()) > MAX_AUX_XML_BYTES {
                return Ok(None);
            }
            xml::parse_model_xml(ctx, view.window(), inline_bytes_used).map(Some)
        })?;
        match outcome {
            Ok(Some(aux_inv)) => {
                let Some(next) = loaded.checked_add(1) else {
                    break;
                };
                loaded = next;
                let doc_key = entry_name.to_ascii_lowercase();
                for dom in &aux_inv.material_domains {
                    for link in &dom.texture_links {
                        if let Some(doc) = &link.document {
                            if container::has_extension(doc, "3dxml") {
                                queue_target(doc, &mut aux_targets, &mut aux_seen);
                            }
                        }
                    }
                }
                catalog.ingest_sections(
                    ctx,
                    Some(archive),
                    &doc_key,
                    MaterialSections {
                        material_refs: &aux_inv.material_refs,
                        material_domains: &aux_inv.material_domains,
                        material_domain_instances: &aux_inv.material_domain_instances,
                        rep_images: &aux_inv.rep_images,
                        rep_image_count: aux_inv.rep_image_count,
                    },
                    mat_stats,
                    losses,
                )?;
            }
            Ok(None) => {
                mat_stats.has_opaque_material_payload = true;
            }
            Err(error) => {
                losses.push(ThreeDxmlLossCode::MaterialDecodePending.note(format!(
                    "auxiliary material/image document `{entry_name}` could not be read: {error}"
                )));
                mat_stats.has_opaque_material_payload = true;
            }
        }
    }
    if aux_capped {
        mat_stats.has_opaque_material_payload = true;
        losses.push(ThreeDxmlLossCode::MaterialDecodePending.note(
            "auxiliary material/image document count cap reached; further documents are not read",
        ));
    }

    catalog.extract_all_rep_images(ctx, Some(archive), ir, mat_stats, losses)?;
    Ok(catalog)
}

/// Applies the materials that the root document lays on occurrences. Runs after
/// the default view properties, whose colour on the same occurrence belongs to
/// the same appearance.
pub(crate) fn finish(
    ctx: &DecodeContext<'_>,
    package: &Package<'_, '_>,
    sink: &mut Sink<'_>,
    meshes: &mut Meshes,
) -> Result<(), CodecError> {
    if package.inventory.material_connections.is_empty() {
        return Ok(());
    }
    let mut lowering = Lowering::new(&meshes.catalog, &mut meshes.materials);
    connection::apply(
        ctx,
        package,
        &package.inventory.material_connections,
        &mut lowering,
        sink,
    )
}

/// Reports the representations, materials and pictures that did not reach the model.
pub(crate) fn report(package: &Package<'_, '_>, meshes: &Meshes, losses: &mut Vec<LossNote>) {
    let inventory = package.inventory;
    let archive_counts = package.counts;
    let tess_stats = &meshes.representations;
    let mat_stats = &meshes.materials;

    let rep_member_count = archive_counts.map_or(0, |counts| counts.representations);
    let decoded_members = u64_from_index(tess_stats.decoded_rep_members.len());
    let undecoded_rep_members = rep_member_count.checked_sub(decoded_members);
    let rep_decl_count = inventory.reference_rep_count;
    let undecoded_rep_decls = rep_decl_count.checked_sub(tess_stats.decoded_rep_decls);
    let has_undecoded_members = undecoded_rep_members.is_some_and(|n| n > 0);
    let has_undecoded_decls = undecoded_rep_decls.is_some_and(|n| n > 0);
    if has_undecoded_members || has_undecoded_decls || tess_stats.missing_or_failed_xml_reps > 0 {
        losses.push(ThreeDxmlLossCode::BodyDecodePending.note(format!(
            "3DXML representation geometry ({} undecoded representation declaration(s), {} undecoded representation archive member(s)) is not decoded into neutral geometry",
            undecoded_rep_decls.unwrap_or(0),
            undecoded_rep_members.unwrap_or(0)
        )));
    }

    for unread in &mat_stats.unread {
        losses.push(
            ThreeDxmlLossCode::MaterialDecodePending
                .note(format!("3DXML materials: {unread} is not mapped")),
        );
    }
    if inventory.materials_capped || inventory.connections_capped {
        losses.push(ThreeDxmlLossCode::MaterialDecodePending.note(
            "3DXML material or connection record limit reached; further records are not read",
        ));
    }
    if !inventory.unread_connection_roles.is_empty() {
        let roles = inventory
            .unread_connection_roles
            .iter()
            .map(|(role, count)| format!("{role} ({count})"))
            .collect::<Vec<_>>()
            .join(", ");
        losses.push(ThreeDxmlLossCode::MaterialDecodePending.note(format!(
            "3DXML material connection content that is not read: {roles}"
        )));
    }

    let mat_ref_count = inventory.material_ref_count;
    let catmaterial = archive_counts.map_or(0, |counts| counts.catmaterial);
    let image_members = archive_counts.map_or(0, |counts| counts.images);
    let resolved_images = u64_from_index(mat_stats.resolved_image_members.len());
    let unresolved_images = image_members > resolved_images;
    if mat_stats.has_opaque_material_payload
        || catmaterial > 0
        || unresolved_images
        || (mat_ref_count > 0 && meshes.catalog.domains_by_id.is_empty())
    {
        losses.push(ThreeDxmlLossCode::MaterialDecodePending.note(
            "3DXML opaque material domains, texture images, or unresolved material definitions are not fully decoded into neutral materials",
        ));
    }
}

#[cfg(test)]
mod tests;
