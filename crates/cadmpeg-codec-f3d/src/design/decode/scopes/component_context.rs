// SPDX-License-Identifier: Apache-2.0
//! The component whose feature list names a record: the paired record names an
//! owner collection, and the context before that collection names the component.

use std::collections::HashMap;

use cadmpeg_core::container::ContainerRole;
use cadmpeg_core::decode::View;
use cadmpeg_core::CodecError;

use crate::bytes::{local_reference_target, TYPED_LOCAL_REFERENCE_LEN};
use crate::container::ContainerScan;
use crate::layout::{
    indexed_design_record_header as indexed_header, paste_context_owner_tail as context_tail,
    paste_typed_context_owner_tail as typed_context_tail,
};
use crate::metastream::{next_indexed_record_offset, IndexedRecordOffsets};
use crate::records::entity_header::SegmentType;
use crate::records::feature::occurrence_transfer::{
    DesignPasteOwner, COMPONENT_TYPE, CONTEXT_TYPE, OWNER_TYPE,
};
use crate::records::feature::scope::{DesignFeatureKind, DesignParameterScope};

type Types<'a> = crate::design::decode::meta::StreamTypes<'a>;

/// The type versions whose layouts [`owners`] reads.
const CONTEXT_VERSION: u32 = 2;
const COLLECTION_VERSION: u32 = 0;
/// The bytes of an untyped local reference.
const PLAIN_REFERENCE_LEN: usize = 11;

/// The target of the local reference after the eight zero bytes of the paired
/// record of `index` at `paired`.
pub(super) fn paired_owner(bytes: &[u8], paired: usize, index: u32) -> Option<u64> {
    (View::u32_le_at(bytes, paired.checked_add(7)?)? == index).then_some(())?;
    let mut view = View::over_retained(bytes);
    view.seek(paired.checked_add(indexed_header::LEN)?)?;
    if view.take(8)? != [0; 8] {
        return None;
    }
    let mut cursor = 0;
    let value = crate::bytes::take_reference(view.unread(), &mut cursor)?
        .into_local()?
        .0;
    Some(value)
}

/// The owner collection and the component that the frame of `context` names:
/// its two last references and its paired record, with the collection directly
/// after them.
pub(super) fn context_owner(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    types: &Types<'_>,
    context: u32,
    (context_at, paired): (usize, usize),
) -> Option<DesignPasteOwner> {
    if next_indexed_record_offset(bytes, context_at.checked_add(1)?) != Some(paired) {
        return None;
    }
    let is = |record: u32, guid: &str| {
        types
            .get(&u64::from(record))
            .is_some_and(|(kind, _)| kind.eq_ignore_ascii_case(guid))
    };
    let (collection, tail) = [
        (
            PLAIN_REFERENCE_LEN,
            context_tail::LEN - context_tail::PAIRED_HEADER,
        ),
        (
            TYPED_LOCAL_REFERENCE_LEN,
            typed_context_tail::LEN - typed_context_tail::PAIRED_HEADER,
        ),
    ]
    .into_iter()
    .find_map(|(width, tail)| {
        let typed = width == TYPED_LOCAL_REFERENCE_LEN;
        let at = paired
            .checked_sub(2 * width)
            .filter(|at| *at > context_at)?;
        local_reference_target(bytes, at + width, typed).filter(|companion| *companion != 0)?;
        let collection = local_reference_target(bytes, at, typed)?;
        is(collection, OWNER_TYPE).then_some((collection, tail))
    })?;
    let component = u32::try_from(paired_owner(bytes, paired, context)?).ok()?;
    (is(component, COMPONENT_TYPE)
        && records.offsets(collection).first().copied() == paired.checked_add(tail))
    .then_some(DesignPasteOwner {
        collection,
        context,
        component,
    })
}

/// The component of each owner collection of a stream. One context at most
/// stands directly before a collection.
fn owners(bytes: &[u8], records: &IndexedRecordOffsets, types: &Types<'_>) -> HashMap<u64, u32> {
    let mut owners = HashMap::new();
    for (&context, &(kind, version)) in types {
        if !kind.eq_ignore_ascii_case(CONTEXT_TYPE) || version != CONTEXT_VERSION {
            continue;
        }
        let Ok(context) = u32::try_from(context) else {
            continue;
        };
        for frame in records.frames(context) {
            let Some(owner) = context_owner(bytes, records, types, context, frame) else {
                continue;
            };
            let collection = u64::from(owner.collection);
            if types.get(&collection).map(|(_, version)| *version) == Some(COLLECTION_VERSION) {
                owners.insert(collection, owner.component);
            }
        }
    }
    owners
}

/// Whether Fusion lists the features of the kind of `scope` under the component
/// of their owner collection.
pub(crate) fn owner_is_settled(scope: &DesignParameterScope) -> bool {
    matches!(
        scope.kind_name(),
        "Arrange"
            | "As-built"
            | "Assemble"
            | "Base Feature"
            | "C-Pattern"
            | "Chamfer"
            | "CoilPrimitive"
            | "Combine"
            | "CopyPaste"
            | "CopyPasteBodies"
            | "CutPaste"
            | "CutPasteBodies"
            | "DeleteFace"
            | "Draft"
            | "Extrude"
            | "Fillet"
            | "GeometricRelationship"
            | "JointOrigin"
            | "Loft"
            | "Mirror"
            | "MotionLink"
            | "Move"
            | "OffsetFaces"
            | "Pipe"
            | "R-Pattern"
            | "RemoveBody"
            | "Revolve"
            | "Sketch"
            | "Split"
            | "Sweep"
            | "Thread"
            | "WorkPlane"
    )
}

/// Whether `scope` is a joint or a rigid group.
pub(crate) fn is_joint(scope: &DesignParameterScope) -> bool {
    matches!(
        scope.kind(),
        DesignFeatureKind::Assemble | DesignFeatureKind::AsBuilt
    )
}

/// The record index of the component that owns each of `scopes`, by scope id;
/// `None` where the paired record of the scope names no owner collection of one
/// component.
pub(crate) fn scope_components(
    scan: &ContainerScan<'_>,
    scopes: &[DesignParameterScope],
    types: &[SegmentType],
) -> Result<HashMap<String, Option<u32>>, CodecError> {
    let mut components = HashMap::new();
    for entry in scan
        .entries
        .iter()
        .filter(|entry| scan.is_design_stream(entry, ContainerRole::Bulkstream))
    {
        let stream = crate::ids::native_scope(&entry.name);
        let mut scopes = scopes
            .iter()
            .filter(|scope| crate::ids::native_stream(&scope.id) == Some(stream.as_str()))
            .peekable();
        if scopes.peek().is_none() {
            continue;
        }
        let bytes = scan.entry_bytes(&entry.name)?;
        let records = scan.design_record_offsets(&entry.name)?;
        let types = crate::design::decode::meta::stream_types_by_entity(types, &entry.name);
        let owners = owners(bytes, &records, &types);
        components.extend(scopes.map(|scope| {
            let component = usize::try_from(scope.paired_byte_offset())
                .ok()
                .and_then(|paired| paired_owner(bytes, paired, scope.record_index))
                .and_then(|collection| owners.get(&collection).copied());
            (scope.id.clone(), component)
        }));
    }
    Ok(components)
}

#[cfg(test)]
mod tests;
