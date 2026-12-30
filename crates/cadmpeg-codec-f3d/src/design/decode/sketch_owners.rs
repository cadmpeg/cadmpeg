// SPDX-License-Identifier: Apache-2.0
//! Read the components whose collections list the sketches.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::container::ContainerRole;
use cadmpeg_core::decode::View;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::ids::SketchId;
use cadmpeg_ir::ids::ProductDefinitionId;
use cadmpeg_ir::products::ProductDefinition;
use cadmpeg_ir::report::loss::LossNote;

use crate::container::ContainerScan;
use crate::design::sketches::Sketches;
use crate::layout::sketch_owner_reference as owner_ref;
use crate::layout::sketch_owner_typed_reference as typed_owner_ref;
use crate::loss::F3dLossCode;
use cadmpeg_f3d_native::bytes::take_reference;
use cadmpeg_f3d_native::native::F3dNative;

use super::sketch::{
    ordinal_collection_members, SKETCH_CONTAINER_MEMBER_BASE_TYPE_GUID,
    SKETCH_ORDINAL_COLLECTION_GUID,
};

fn reference(view: &mut View<'_>) -> Option<u64> {
    let mut end = 0;
    let parsed = take_reference(view.unread(), &mut end)?;
    let (target, _) = parsed.local()?;
    view.req_take(end).ok()?;
    Some(target)
}

fn collection_owner(whole: View<'_>, members_end: usize) -> Option<u64> {
    [typed_owner_ref::LEN, owner_ref::LEN]
        .into_iter()
        .find_map(|length| {
            let start = whole.end().checked_sub(length)?;
            if start < members_end {
                return None;
            }
            let mut tail = whole.child(start, whole.end())?;
            let target = reference(&mut tail)?;
            (tail.remaining() == 0).then_some(target)
        })
}

pub(crate) struct Components<'a> {
    pub(crate) streams: &'a BTreeMap<String, super::components::StreamComponents>,
    pub(crate) definitions: &'a [ProductDefinition],
    pub(crate) implicit_roots: &'a BTreeSet<ProductDefinitionId>,
}

pub(crate) fn read(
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
        let stream = cadmpeg_f3d_native::ids::native_scope(&entry.name);
        let Some(meta) = super::meta::metadata_for_bulk_stream(scan, &entry.name)? else {
            continue;
        };
        let view = scan
            .entry_view(&entry.name)
            .ok_or_else(|| CodecError::malformed("missing Design stream"))?;
        let typed = super::meta::scan_typed_primary_frames(
            scan,
            &entry.name,
            &meta,
            SKETCH_ORDINAL_COLLECTION_GUID,
            "sketch owner collection",
        )?;
        let mut entities = BTreeMap::new();
        let mut collection_owners = BTreeMap::new();
        let mut root_members = Vec::new();
        for (_, error) in typed.refused {
            losses.push(F3dLossCode::SketchOwnerUnresolved.note(format!(
                "A sketch collection has no usable record; its sketches remain at the design root: {error}"
            )));
        }
        for frame in typed.frames {
            if ![3, 4].contains(&frame.design_type.version)
                || frame.design_type.module != "Geometry"
                || !frame
                    .design_type
                    .has_base(SKETCH_CONTAINER_MEMBER_BASE_TYPE_GUID)
            {
                continue;
            }
            let frame_view = view
                .child(frame.start, frame.end)
                .ok_or_else(|| CodecError::malformed("invalid sketch collection extent"))?;
            let Some(collection) =
                ordinal_collection_members(frame_view.unread(), frame.design_type.version)
            else {
                losses.push(F3dLossCode::SketchOwnerUnresolved.note(
                    "A sketch collection frame does not decode; its sketches remain at the design root.",
                ));
                continue;
            };
            let members_end = frame_view
                .position()
                .checked_add(collection.end)
                .ok_or_else(|| CodecError::malformed("sketch collection end overflow"))?;
            let Some(owner) = collection_owner(frame_view, members_end) else {
                collection_owners.insert(
                    frame.entity_id,
                    Some(design_root(components.streams.get(&stream))),
                );
                root_members.extend(collection.targets());
                continue;
            };
            let definition = components
                .streams
                .get(&stream)
                .and_then(|stream| stream.roots.get(&owner))
                .map(|owner| crate::record_ids::neutral_component_id(&owner.context_uuid));
            collection_owners.insert(frame.entity_id, definition.clone());
            for member in collection.targets() {
                cadmpeg_core::decode::insert_unique_with(&mut entities, member, || {
                    definition.clone()
                });
            }
        }
        for member in root_members {
            entities
                .entry(member)
                .or_insert_with(|| Some(design_root(components.streams.get(&stream))));
        }
        for placement in native.design_sketch_placements.iter().filter(|placement| {
            cadmpeg_f3d_native::ids::native_stream(&placement.id) == Some(stream.as_str())
        }) {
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

fn design_root(stream: Option<&super::components::StreamComponents>) -> ProductDefinitionId {
    stream
        .and_then(super::components::StreamComponents::root)
        .map_or_else(
            cadmpeg_f3d_native::ids::archive_product_definition_id,
            |root| crate::record_ids::neutral_component_id(&root.context_uuid),
        )
}

fn placement_owner<'a>(
    visibility: Option<cadmpeg_f3d_native::records::sketch_placement::DesignSketchVisibility>,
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
    let document = cadmpeg_f3d_native::ids::archive_product_definition_id();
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
