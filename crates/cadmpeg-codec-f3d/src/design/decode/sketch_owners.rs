// SPDX-License-Identifier: Apache-2.0
//! Read the components whose collections list the sketches.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::container::ContainerRole;
use cadmpeg_core::decode::{DecodeContext, ParseError, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::ids::SketchId;
use cadmpeg_ir::ids::ProductDefinitionId;
use cadmpeg_ir::products::ProductDefinition;
use cadmpeg_ir::report::loss::LossNote;

use crate::bytes::take_reference;
use crate::container::ContainerScan;
use crate::design::sketches::Sketches;
use crate::layout::sketch_ordinal_collection_prefix as prefix;
use crate::layout::sketch_owner_collection_legacy_list_prefix as legacy;
use crate::layout::sketch_owner_reference as owner_ref;
use crate::layout::sketch_owner_typed_reference as typed_owner_ref;
use crate::loss::F3dLossCode;
use crate::native::F3dNative;

use super::sketch::SKETCH_CONTAINER_TYPE_GUID;

const COLLECTION_GUID: &str = "5275CBA4-3D7D-40DC-A651-1DFF3FC8AFBF";

/// A collection frame that does not decode, or a decode-budget failure.
#[derive(Debug)]
enum OwnerError {
    Framing,
    Codec(CodecError),
}

impl From<ParseError> for OwnerError {
    fn from(_: ParseError) -> Self {
        Self::Framing
    }
}

impl From<CodecError> for OwnerError {
    fn from(error: CodecError) -> Self {
        Self::Codec(error)
    }
}

fn invalid(_: View<'_>) -> OwnerError {
    OwnerError::Framing
}

fn lp_bytes<'a>(view: &mut View<'a>) -> Result<&'a [u8], OwnerError> {
    let length = view.req_u32_le()?;
    let count = view
        .counted(u64::from(length), 1)
        .ok_or_else(|| invalid(*view))?;
    Ok(view.req_take(count.get())?)
}

fn reference(view: &mut View<'_>) -> Result<u64, OwnerError> {
    let mut end = 0;
    let parsed = take_reference(view.unread(), &mut end).ok_or_else(|| invalid(*view))?;
    let (target, _) = parsed.local().ok_or_else(|| invalid(*view))?;
    view.req_take(end)?;
    Ok(target)
}

struct Collection {
    members: Vec<u64>,
    owner: Option<u64>,
}

fn parse_collection(
    ctx: &DecodeContext<'_>,
    mut view: View<'_>,
    version: u32,
) -> Result<Collection, OwnerError> {
    let whole = view;
    view.req_take(prefix::ZERO_RUN)?;
    if view
        .req_take(prefix::LEN - prefix::ZERO_RUN)?
        .iter()
        .any(|byte| *byte != 0)
    {
        return Err(invalid(view));
    }
    let mut has_counter = false;
    match view.req_u8()? {
        0 => {}
        1 => {
            let declared = view.req_u32_le()?;
            let count = view
                .counted(u64::from(declared), 16)
                .ok_or_else(|| invalid(view))?;
            for _ in 0..count.get() {
                let name = lp_bytes(&mut view)?;
                if lp_bytes(&mut view)? != b"IntrinsicMetaTypeuint64" {
                    return Err(invalid(view));
                }
                view.req_u64_le()?;
                has_counter |= name == b"crv_tag_id_idx";
            }
        }
        _ => return Err(invalid(view)),
    }
    if !has_counter {
        return Err(invalid(view));
    }
    if version == 3 {
        view.req_take(legacy::LEN)?;
    }
    let declared = view.req_u32_le()?;
    let count = view
        .counted(u64::from(declared), owner_ref::LEN)
        .ok_or_else(|| invalid(view))?;
    let mut members = ctx.alloc_filled_bounded(count, 0, "F3D sketch collection members")?;
    let mut run_is_typed = None;
    for member in &mut members {
        let mut end = 0;
        let parsed = take_reference(view.unread(), &mut end).ok_or_else(|| invalid(view))?;
        let Some((target, inline_type)) = parsed.local() else {
            return Err(invalid(view));
        };
        let typed = match inline_type {
            None => false,
            Some(guid) => {
                if version != 3 || !guid.eq_ignore_ascii_case(SKETCH_CONTAINER_TYPE_GUID) {
                    return Err(invalid(view));
                }
                true
            }
        };
        if target == 0 || *run_is_typed.get_or_insert(typed) != typed {
            return Err(invalid(view));
        }
        view.req_take(end)?;
        *member = target;
    }
    let owner = [typed_owner_ref::LEN, owner_ref::LEN]
        .into_iter()
        .find_map(|length| {
            let start = whole.end().checked_sub(length)?;
            if start < view.position() {
                return None;
            }
            let mut tail = whole.child(start, whole.end())?;
            let target = reference(&mut tail).ok()?;
            (tail.remaining() == 0).then_some(target)
        });
    Ok(Collection { members, owner })
}

/// The components of a document, and the definitions that stand for them.
pub(crate) struct Components<'a> {
    pub(crate) streams: &'a BTreeMap<String, super::components::StreamComponents>,
    pub(crate) definitions: &'a [ProductDefinition],
    /// The components that the definition of the document stands for.
    pub(crate) implicit_roots: &'a BTreeSet<ProductDefinitionId>,
}

/// The definition of the component whose sketch collection lists each planar
/// sketch of `sketches`: that of the document for a component it stands for.
pub(crate) fn read(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan<'_>,
    native: &F3dNative,
    sketches: &Sketches,
    components: &Components<'_>,
    losses: &mut Vec<LossNote>,
) -> Result<BTreeMap<SketchId, ProductDefinitionId>, CodecError> {
    if sketches.planar.is_empty() {
        return Ok(BTreeMap::new());
    }
    let mut owners = BTreeMap::new();
    for entry in scan
        .entries
        .iter()
        .filter(|entry| scan.is_design_stream(entry, ContainerRole::Bulkstream))
    {
        let stream = crate::ids::native_scope(&entry.name);
        let Some(meta) = super::meta::metadata_for_bulk_stream(scan, &entry.name)? else {
            continue;
        };
        let view = scan
            .entry_view(&entry.name)
            .ok_or_else(|| CodecError::malformed("missing Design stream"))?;
        let frames = super::meta::scan_typed_primary_frames(
            scan,
            &entry.name,
            &meta,
            COLLECTION_GUID,
            "sketch owner collection",
        )?;
        let mut entities = BTreeMap::new();
        let mut collection_owners = BTreeMap::new();
        let mut root_members = Vec::new();
        for frame in frames {
            if ![3, 4].contains(&frame.design_type.version)
                || frame.design_type.module != "Geometry"
                || !frame
                    .design_type
                    .base_type_guid
                    .value()
                    .is_some_and(|base| {
                        base.as_str()
                            .eq_ignore_ascii_case("A7AEA631-985B-4DD1-8CE2-DE2C-14B54081")
                    })
            {
                continue;
            }
            let frame_view = view
                .child(frame.start, frame.end)
                .ok_or_else(|| CodecError::malformed("invalid sketch collection extent"))?;
            let collection = match parse_collection(ctx, frame_view, frame.design_type.version) {
                Ok(collection) => collection,
                Err(OwnerError::Framing) => {
                    losses.push(F3dLossCode::SketchOwnerUnresolved.note(
                        "A sketch collection frame does not decode; its sketches remain at the design root.",
                    ));
                    continue;
                }
                Err(OwnerError::Codec(error)) => return Err(error),
            };
            // A collection without an owner reference holds Design-root sketches.
            let Some(owner) = collection.owner else {
                collection_owners.insert(
                    frame.entity_id,
                    Some(design_root(components.streams.get(&stream))),
                );
                root_members.extend(collection.members);
                continue;
            };
            let definition = components
                .streams
                .get(&stream)
                .and_then(|stream| stream.roots.get(&owner))
                .map(|owner| crate::record_ids::neutral_component_id(&owner.context_uuid));
            collection_owners.insert(frame.entity_id, definition.clone());
            for member in collection.members {
                match entities.entry(member) {
                    std::collections::btree_map::Entry::Vacant(entry) => {
                        entry.insert(definition.clone());
                    }
                    std::collections::btree_map::Entry::Occupied(mut entry) => {
                        entry.insert(None);
                    }
                }
            }
        }
        for member in root_members {
            entities
                .entry(member)
                .or_insert_with(|| Some(design_root(components.streams.get(&stream))));
        }
        for placement in native
            .design_sketch_placements
            .iter()
            .filter(|placement| crate::ids::native_stream(&placement.id) == Some(stream.as_str()))
        {
            let id = crate::record_ids::neutral_sketch_id(placement);
            let owner = placement_owner(
                placement.visibility,
                placement.entity_id.suffix(),
                &collection_owners,
                &entities,
            );
            if let Some(owner) = owner {
                owners.insert(id, owner.clone());
            }
        }
    }
    let planar = sketches.planar.iter().map(|sketch| &sketch.id).collect();
    Ok(listed(owners, &planar, components, losses))
}

/// The definition of the root component of a stream: that of the document where
/// no record names one root component.
fn design_root(stream: Option<&super::components::StreamComponents>) -> ProductDefinitionId {
    stream
        .and_then(|stream| match stream.root_component {
            Some(root) => stream.roots.get(&root),
            None if stream.roots.len() == 1 => stream.roots.values().next(),
            None => None,
        })
        .map_or_else(crate::ids::archive_product_definition_id, |root| {
            crate::record_ids::neutral_component_id(&root.context_uuid)
        })
}

fn placement_owner<'a>(
    visibility: Option<crate::records::sketch_placement::DesignSketchVisibility>,
    entity: u64,
    collection_owners: &'a BTreeMap<u64, Option<ProductDefinitionId>>,
    entities: &'a BTreeMap<u64, Option<ProductDefinitionId>>,
) -> Option<&'a Option<ProductDefinitionId>> {
    match visibility {
        Some(visibility) => visibility
            .ordinal_collection
            .and_then(|collection| collection_owners.get(&collection.get())),
        None => entities.get(&entity),
    }
}

fn listed(
    owners: BTreeMap<SketchId, Option<ProductDefinitionId>>,
    sketches: &BTreeSet<&SketchId>,
    components: &Components<'_>,
    losses: &mut Vec<LossNote>,
) -> BTreeMap<SketchId, ProductDefinitionId> {
    let document = crate::ids::archive_product_definition_id();
    let mut listed = BTreeMap::new();
    for (sketch, owner) in owners {
        if !sketches.contains(&sketch) {
            continue;
        }
        let Some(owner) = owner else {
            losses.push(F3dLossCode::SketchOwnerUnresolved.note(
                "A sketch collection owner reference does not resolve to one component definition; the sketch remains at the design root.",
            ));
            continue;
        };
        if components
            .definitions
            .iter()
            .any(|definition| definition.id == owner)
        {
            listed.insert(sketch, owner);
        } else if owner == document || components.implicit_roots.contains(&owner) {
            listed.insert(sketch, document.clone());
        } else {
            losses.push(F3dLossCode::SketchOwnerUnresolved.note(
                "A sketch collection names a component without a projected product definition; the sketch remains at the design root.",
            ));
        }
    }
    listed
}

#[cfg(test)]
mod tests;
