// SPDX-License-Identifier: Apache-2.0
//! References between records and between the documents of one archive.
//!
//! An id is local to its document. Records of the root document keep their
//! ids. A record of another document gets the id `<member>#<id>`.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_container::{ArchiveSnapshot, ZipCompression};
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::report::loss::LossNote;

use crate::container::{self, MemberIndex, MAX_ROOT_XML_BYTES};
use crate::loss::ThreeDxmlLossCode;
use crate::package::add_u64;
use crate::xml::{self, InlineXmlRep, MaterialDocInventory, ModelInventory};
use crate::xml_util::{normalize_associated_target, parse_urn_target, UrnTarget};

// resource-cap: MAX_REFERENCED_DOCUMENTS = 4
const MAX_REFERENCED_DOCUMENTS: usize = 65_536;

#[derive(Default)]
struct Queue {
    /// Member names in the order in which the read reaches them.
    members: Vec<String>,
    seen: BTreeSet<String>,
    missing: BTreeSet<String>,
    unlinked_representations: u64,
    capped: bool,
}

impl Queue {
    /// The qualified id for a reference made by a record of `current`, where
    /// `current` is `None` for the root document.
    fn qualify(
        &mut self,
        raw: &str,
        current: Option<&str>,
        snapshot: Option<&ArchiveSnapshot<'_>>,
        member_index: Option<&MemberIndex>,
        root_member: Option<&str>,
    ) -> String {
        let target = parse_urn_target(raw);
        let member = match target.document {
            None => current.map(str::to_owned),
            Some(document) => {
                match snapshot.and_then(|snap| {
                    container::resolve_member_name_indexed(snap, member_index, document)
                }) {
                    Some(entry) => {
                        let name = entry.name.clone();
                        if root_member.is_some_and(|root| name.eq_ignore_ascii_case(root)) {
                            None
                        } else if self.seen.contains(&name) {
                            Some(name)
                        } else if self.members.len() < MAX_REFERENCED_DOCUMENTS {
                            self.seen.insert(name.clone());
                            self.members.push(name.clone());
                            Some(name)
                        } else {
                            self.capped = true;
                            Some(name)
                        }
                    }
                    None => {
                        self.missing.insert(document.to_owned());
                        Some(document.to_owned())
                    }
                }
            }
        };
        match member {
            Some(member) => format!("{member}#{}", target.id),
            None => target.id.to_owned(),
        }
    }

    /// Gives every id and reference of one document its qualified form and
    /// attaches `RepFormat` records and set representations to their
    /// `ReferenceRep`.
    fn normalize(
        &mut self,
        inventory: &mut ModelInventory,
        current: Option<&str>,
        snapshot: Option<&ArchiveSnapshot<'_>>,
        member_index: Option<&MemberIndex>,
        root_member: Option<&str>,
    ) {
        let own = |id: &str| match current {
            Some(member) => format!("{member}#{id}"),
            None => id.to_owned(),
        };
        let mut set: BTreeMap<&str, &str> = BTreeMap::new();
        for rep in &inventory.set_representations {
            if set.insert(rep.id.as_str(), rep.xml.as_str()).is_some() {
                add_u64(&mut self.unlinked_representations, 1);
            }
        }
        let mut used = BTreeSet::new();
        let mut rep_by_id: BTreeMap<String, usize> = BTreeMap::new();
        for (index, rep) in inventory.rep_refs.iter().enumerate() {
            if rep_by_id.contains_key(&rep.id) {
                add_u64(&mut self.unlinked_representations, 1);
            } else {
                rep_by_id.insert(rep.id.clone(), index);
            }
        }
        let mut inline = Vec::new();
        for record in &inventory.rep_format_records {
            let owner = parse_urn_target(&record.owner);
            let owner_is_local = owner.document.is_none_or(|doc| {
                current.is_some_and(|member| doc.eq_ignore_ascii_case(member))
                    || (current.is_none()
                        && root_member.is_some_and(|root| doc.eq_ignore_ascii_case(root)))
            });
            let Some(rep) = owner_is_local
                .then(|| rep_by_id.get(owner.id))
                .flatten()
                .and_then(|&index| inventory.rep_refs.get_mut(index))
            else {
                add_u64(&mut self.unlinked_representations, 1);
                continue;
            };
            if let Some(format) = &record.format {
                let count = inventory.rep_formats.entry(format.clone()).or_insert(0);
                add_u64(count, 1);
                rep.format = Some(format.clone());
            }
            let Some(file) = &record.associated_file else {
                continue;
            };
            let target = parse_urn_target(file);
            match target {
                UrnTarget {
                    document: None,
                    id,
                    is_representation: true,
                } => match set.get(id) {
                    Some(xml) => {
                        used.insert(id.to_owned());
                        inline.push(InlineXmlRep {
                            owner_rep_id: Some(own(&rep.id)),
                            xml: (*xml).to_owned(),
                        });
                    }
                    None => {
                        add_u64(&mut self.unlinked_representations, 1);
                    }
                },
                _ => {
                    let member = normalize_associated_target(file);
                    rep.is_authored = crate::xml_util::is_authored_catia_member(&member);
                    rep.associated_file = Some(member);
                }
            }
        }
        let unused = set.keys().filter(|id| !used.contains(**id)).count();
        add_u64(
            &mut self.unlinked_representations,
            cadmpeg_core::decode::u64_from_index(unused),
        );
        for rep in &mut inventory.inline_xml_reps {
            if let Some(owner) = &mut rep.owner_rep_id {
                *owner = own(owner);
            }
        }
        inventory.inline_xml_reps.extend(inline);

        for record in &mut inventory.product_refs {
            record.id = own(&record.id);
        }
        for record in &mut inventory.rep_refs {
            record.id = own(&record.id);
        }
        for record in &mut inventory.product_instances {
            record.id = own(&record.id);
            for reference in [&mut record.aggregated_by, &mut record.instance_of]
                .into_iter()
                .flatten()
            {
                *reference = self.qualify(reference, current, snapshot, member_index, root_member);
            }
        }
        for record in &mut inventory.rep_instances {
            record.id = own(&record.id);
            for reference in [&mut record.aggregated_by, &mut record.instance_of]
                .into_iter()
                .flatten()
            {
                *reference = self.qualify(reference, current, snapshot, member_index, root_member);
            }
        }
        for connection in &mut inventory.material_connections {
            connection.id = own(&connection.id);
            if let Some(material) = &mut connection.material {
                if material.document.is_none() {
                    if let Some(member) = current {
                        material.document = Some(member.to_owned());
                    }
                }
            }
            for step in &mut connection.path {
                if snapshot.is_none() {
                    // A standalone document names itself in `urn:3DXML:<doc>#<id>`.
                    step.document = None;
                    continue;
                }
                let raw = match &step.document {
                    Some(doc) => format!("urn:3DXML:{doc}#{}", step.fragment),
                    None => step.fragment.clone(),
                };
                step.fragment = self.qualify(&raw, current, snapshot, member_index, root_member);
                step.document = None;
            }
        }
        inventory.set_representations = Vec::new();
        inventory.rep_format_records = Vec::new();
    }
}

fn read_document(
    ctx: &DecodeContext<'_>,
    snapshot: &ArchiveSnapshot<'_>,
    member: &str,
    inline_bytes_used: &mut usize,
) -> Result<Result<ModelInventory, String>, CodecError> {
    let Some(entry) = snapshot.entry(member) else {
        return Ok(Err("is absent".to_owned()));
    };
    if entry.encrypted {
        return Ok(Err("is encrypted".to_owned()));
    }
    if entry.uncompressed_size > MAX_ROOT_XML_BYTES
        || !matches!(
            entry.compression,
            ZipCompression::Stored | ZipCompression::Deflate | ZipCompression::Zstd
        )
    {
        return Ok(Err(
            "exceeds the size bound or uses an unsupported method".to_owned()
        ));
    }
    let outcome = ctx.run_part(|| {
        let view = snapshot.open(ctx, member)?;
        if cadmpeg_core::decode::u64_from_index(view.window().len()) > MAX_ROOT_XML_BYTES {
            return Ok(None);
        }
        xml::parse_model_xml(ctx, view.window(), inline_bytes_used).map(Some)
    })?;
    match outcome {
        Ok(Some(inventory)) => Ok(Ok(inventory)),
        Ok(None) => Ok(Err("exceeds the size bound".to_owned())),
        Err(error) => Ok(Err(format!("could not be read: {error}"))),
    }
}

/// Reads every document that the product structure refers to and adds its
/// records to `root`.
pub(crate) fn resolve(
    ctx: &DecodeContext<'_>,
    snapshot: Option<&ArchiveSnapshot<'_>>,
    member_index: Option<&MemberIndex>,
    root_member: Option<&str>,
    root: &mut ModelInventory,
    inline_bytes_used: &mut usize,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let mut queue = Queue::default();
    queue.normalize(root, None, snapshot, member_index, root_member);
    let mut unreadable = 0_u64;
    let mut first_unreadable = None;
    let mut unread_views = 0_u64;
    let mut next = 0_usize;
    while let Some(member) = queue.members.get(next).cloned() {
        next = next.checked_add(1).unwrap_or(next);
        let Some(snapshot) = snapshot else {
            break;
        };
        let mut inventory = match read_document(ctx, snapshot, &member, inline_bytes_used)? {
            Ok(inventory) => inventory,
            Err(reason) => {
                add_u64(&mut unreadable, 1);
                first_unreadable.get_or_insert(format!("`{member}` {reason}"));
                continue;
            }
        };
        if !inventory.default_view_properties.is_empty()
            || !inventory.viewpoints.is_empty()
            || !inventory.unread_view_content.is_empty()
        {
            add_u64(&mut unread_views, 1);
        }
        queue.normalize(
            &mut inventory,
            Some(&member),
            Some(snapshot),
            member_index,
            root_member,
        );
        merge(root, &member, inventory);
    }

    if let Some(first) = first_unreadable {
        losses.push(ThreeDxmlLossCode::DocumentMemberUnreadable.note(format!(
            "{unreadable} referenced document(s) are not read; the first: {first}"
        )));
    }
    if let Some(first) = queue.missing.first() {
        losses.push(ThreeDxmlLossCode::DocumentReferenceUnresolved.note(format!(
            "{} referenced document(s) are not members of the input; the first: `{first}`",
            queue.missing.len()
        )));
    }
    if queue.capped {
        losses.push(
            ThreeDxmlLossCode::ProductStructureIncomplete
                .note("referenced document count cap reached; further documents are not read"),
        );
    }
    if unread_views > 0 {
        losses.push(ThreeDxmlLossCode::StructureElementUnread.note(format!(
            "{unread_views} referenced document(s) hold a default view that is not read"
        )));
    }
    if queue.unlinked_representations > 0 {
        losses.push(ThreeDxmlLossCode::ProductStructureIncomplete.note(format!(
            "{} representation record(s) have no matching `ReferenceRep` or representation",
            queue.unlinked_representations
        )));
    }
    Ok(())
}

fn merge(root: &mut ModelInventory, member: &str, other: ModelInventory) {
    add_u64(&mut root.reference_3d_count, other.reference_3d_count);
    add_u64(&mut root.instance_3d_count, other.instance_3d_count);
    add_u64(&mut root.reference_rep_count, other.reference_rep_count);
    add_u64(&mut root.instance_rep_count, other.instance_rep_count);
    add_u64(&mut root.material_ref_count, other.material_ref_count);
    add_u64(&mut root.rep_image_count, other.rep_image_count);
    for section in other.root_sections {
        if !root
            .root_sections
            .iter()
            .any(|existing| existing == &section)
        {
            root.root_sections.push(section);
        }
    }
    for (format, count) in other.rep_formats {
        let total = root.rep_formats.entry(format).or_insert(0);
        add_u64(total, count);
    }
    for (name, count) in other.unread_elements {
        let total = root.unread_elements.entry(name).or_insert(0);
        add_u64(total, count);
    }
    for (name, count) in other.unread_sections {
        let total = root.unread_sections.entry(name).or_default();
        *total = total.checked_add(count).unwrap_or(*total);
    }
    for (name, count) in other.unread_connection_roles {
        let total = root.unread_connection_roles.entry(name).or_insert(0);
        add_u64(total, count);
    }
    add_u64(
        &mut root.malformed_matrix_count,
        other.malformed_matrix_count,
    );
    root.structure_capped |= other.structure_capped;
    root.materials_capped |= other.materials_capped;
    root.connections_capped |= other.connections_capped;
    root.product_refs.extend(other.product_refs);
    root.product_instances.extend(other.product_instances);
    root.rep_refs.extend(other.rep_refs);
    root.rep_instances.extend(other.rep_instances);
    root.inline_xml_reps.extend(other.inline_xml_reps);
    root.material_connections.extend(other.material_connections);
    if !other.material_refs.is_empty()
        || !other.material_domains.is_empty()
        || !other.material_domain_instances.is_empty()
        || !other.rep_images.is_empty()
    {
        root.material_docs.push(MaterialDocInventory {
            doc_key: member.to_ascii_lowercase(),
            material_refs: other.material_refs,
            material_domains: other.material_domains,
            material_domain_instances: other.material_domain_instances,
            rep_images: other.rep_images,
            rep_image_count: other.rep_image_count,
        });
    }
}
