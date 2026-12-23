// SPDX-License-Identifier: Apache-2.0
//! Segment-index, stream-link, and body-lineage extractors and record types.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::container::{Container, SegmentStreamWrapper};
use crate::parasolid::{Stream, StreamKind};
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;

use crate::native::features::{
    FeatureBodyDataBlockUse, FeatureBodyReference, FeatureBooleanOperation, FeatureInputBlock,
    FeatureOperationBodyOperand, FeatureOperationLabel,
};
use crate::native::om::{DataBlock, DataBlockRole, OmSchemaRole};
pub(super) mod om_location;
use om_location::OmLocation;
mod row_wire;

/// Classify the semantic role of one linked OM registry.
///
/// `UGS::OM::SaveAuditTrail` is a common class declaration carried by the
/// specialized model registries. It identifies an audit-only registry only
/// when no specialized marker is present. Multiple specialized markers are
/// unresolved because no role-specific extractor can select one safely.
fn classify_om_schema_role(section: &crate::om::Section<'_>) -> OmSchemaRole {
    let has = |name| {
        section
            .types
            .iter()
            .any(|definition| definition.name == name)
    };
    let mut specialized_roles = [
        ("UGS::FEATURE_RECORD", OmSchemaRole::FeatureHistory),
        ("UGS::EXP_expression", OmSchemaRole::Expressions),
        ("UGS::Solid::Topol", OmSchemaRole::Model),
        ("UGS::OCC_instance", OmSchemaRole::Assembly),
    ]
    .into_iter()
    .filter_map(|(name, role)| has(name).then_some(role));
    match (specialized_roles.next(), specialized_roles.next()) {
        (Some(role), None) => role,
        (None, _) if has("UGS::OM::SaveAuditTrail") => OmSchemaRole::AuditTrail,
        (None, _) => OmSchemaRole::Other,
        _ => OmSchemaRole::Ambiguous,
    }
}

/// One row retained from the canonical `UG_PART` segment index.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct SegmentIndexRow {
    /// Globally unique row identity.
    pub(super) id: String,
    /// Zero-based row ordinal.
    ordinal: u32,
    /// First little-endian row word.
    type_code: u32,
    /// Second little-endian row word.
    subtype_code: u32,
    /// Third little-endian row word.
    value: u32,
    /// Directory entry containing the index.
    source_entry: String,
    /// Absolute file offset of the row.
    pub(super) source_offset: u64,
}

/// Decode the canonical `UG_PART` segment-index rows.
pub(super) fn segment_index_rows(
    ctx: &DecodeContext<'_>,
    container: &Container,
) -> Result<Vec<SegmentIndexRow>, CodecError> {
    let Some((entry, index)) = container.segment_index() else {
        return Ok(Vec::new());
    };
    let entry_offset = entry.file_span().map_or(0, |(offset, _)| offset);
    let count = index.rows().count();
    ctx.charge_entities(
        cadmpeg_core::decode::u64_from_index(count),
        "nx segment index rows",
    )?;
    let mut rows = Vec::new();

    for (ordinal, row) in index.rows().enumerate() {
        let ordinal_u32 = u32::try_from(ordinal)
            .map_err(|_| CodecError::malformed("NX segment index row ordinal overflows u32"))?;
        let id = format!("nx:segment-index:row#{ordinal}");
        let source_entry = entry.name.clone();
        let byte_offset = ordinal
            .checked_mul(12)
            .and_then(|offset| u64::try_from(offset).ok())
            .and_then(|offset| entry_offset.checked_add(offset))
            .ok_or_else(|| CodecError::malformed("NX segment index row offset overflows"))?;
        rows.push(SegmentIndexRow {
            id,
            ordinal: ordinal_u32,
            type_code: row.type_code,
            subtype_code: row.subtype_code,
            value: row.value,
            source_entry,
            source_offset: byte_offset,
        });
    }
    Ok(rows)
}

/// Word position within one segment-index row.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum SegmentIndexSlot {
    /// First row word.
    TypeCode,
    /// Second row word.
    SubtypeCode,
    /// Third row word.
    Value,
}

/// Validated link from a segment-index word to a compressed stream wrapper.
#[derive(Debug, PartialEq, Eq, Deserialize)]
#[cfg_attr(not(test), derive(Clone))]
#[serde(try_from = "row_wire::Wire")]
pub(super) struct SegmentStreamLink {
    /// Globally unique link identity.
    pub(super) id: String,
    /// Owning segment-index row.
    row: usize,
    /// Row word containing the wrapper offset.
    slot: SegmentIndexSlot,
    /// Zero-based ordinal in the retained stream roster.
    pub(super) stream_ordinal: u32,
    /// Decoded stream classification.
    pub(super) stream_kind: crate::parasolid::StreamKind,
    /// Bytes from the wrapper start to its zlib header.
    wrapper_byte_len: u32,
    /// Absolute file offset of the wrapper.
    pub(super) source_offset: u64,
}

#[derive(Clone, Copy)]
struct SegmentStreamCandidate {
    wrapper: SegmentStreamWrapper,
    slot: SegmentIndexSlot,
    stream_ordinal: usize,
    stream_kind: StreamKind,
}

fn segment_stream_candidates<'a>(
    container: &'a Container<'_>,
    streams: &'a [Stream],
) -> impl Iterator<Item = SegmentStreamCandidate> + 'a {
    container
        .segment_stream_wrappers()
        .filter_map(move |wrapper| {
            let slot = match wrapper.word_ordinal {
                0 => SegmentIndexSlot::TypeCode,
                1 => SegmentIndexSlot::SubtypeCode,
                2 => SegmentIndexSlot::Value,
                _ => return None,
            };
            streams
                .iter()
                .enumerate()
                .find(|(_, stream)| {
                    stream.file_offset == wrapper.zlib_offset
                        && stream.consumed
                            == cadmpeg_core::decode::u64_from_index(wrapper.compressed_byte_len)
                })
                .map(|(stream_ordinal, stream)| SegmentStreamCandidate {
                    wrapper,
                    slot,
                    stream_ordinal,
                    stream_kind: stream.kind(),
                })
        })
}

#[cfg(test)]
std::thread_local! {
    static STREAM_LINK_CLONE_COUNT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
impl Clone for SegmentStreamLink {
    fn clone(&self) -> Self {
        STREAM_LINK_CLONE_COUNT.with(|count| count.set(count.get() + 1));
        Self {
            id: self.id.clone(),
            row: self.row,
            slot: self.slot,
            stream_ordinal: self.stream_ordinal,
            stream_kind: self.stream_kind,
            wrapper_byte_len: self.wrapper_byte_len,
            source_offset: self.source_offset,
        }
    }
}

/// Body-image identity carried beside one validated Parasolid stream wrapper.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct SegmentBodyBinding {
    /// Globally unique binding identity.
    pub(crate) id: String,
    /// Validated stream-wrapper link owning the metadata tuple.
    pub(crate) stream_link: String,
    /// Zero-based stream ordinal in the retained stream roster.
    pub(crate) stream_ordinal: u32,
    /// Partition or plain cached-body stream classification.
    pub(crate) stream_kind: crate::parasolid::StreamKind,
    /// Object index used by feature-history body operands.
    pub(crate) body_object_index: u32,
    /// Second object index naming the same body image in feature history.
    pub(crate) body_alias_object_index: u32,
    /// Serialized role word completing the five-word segment tuple.
    pub(crate) stream_role: u32,
    /// Absolute file offset of the object-index word in the segment index.
    pub(crate) source_offset: u64,
}

/// Bindings named by a stored operation body-write or either segment-use link.
pub(crate) fn written_bindings(
    namespace: &cadmpeg_ir::native::NativeNamespace,
    bindings: &[SegmentBodyBinding],
) -> Result<std::collections::BTreeSet<String>, cadmpeg_ir::native::NativeConvertError> {
    let writes = namespace
        .arena_as::<super::features::FeatureOperationBodyWrite>("feature_operation_body_writes")?;
    let images = namespace.arena_as::<super::features::FeatureOperationBodyImageSegmentUse>(
        "feature_operation_body_image_segment_uses",
    )?;
    let identities = namespace
        .arena_as::<super::features::FeatureOperationBodyIdentitySegmentUse>(
            "feature_operation_body_identity_segment_uses",
        )?;
    let written = writes
        .iter()
        .map(|write| u32::from(write.frame.body_identity()))
        .collect::<std::collections::BTreeSet<_>>();
    Ok(bindings
        .iter()
        .filter(|binding| {
            written.contains(&binding.body_object_index)
                || written.contains(&binding.body_alias_object_index)
        })
        .map(|binding| binding.id.clone())
        .chain(images.into_iter().map(|use_| use_.segment_body_binding))
        .chain(identities.into_iter().map(|use_| use_.segment_body_binding))
        .collect())
}

/// Return the one segment body binding named by an object index.
///
/// A primary-body or operand relation is valid only when the index matches
/// exactly one alias pair. Zero matches and alias collisions are unresolved.
pub(super) fn unique_segment_body_binding(
    object_index: u32,
    bindings: &[SegmentBodyBinding],
) -> Option<&SegmentBodyBinding> {
    let mut matches = bindings.iter().filter(|binding| {
        binding.body_object_index == object_index || binding.body_alias_object_index == object_index
    });
    let binding = matches.next()?;
    matches.next().is_none().then_some(binding)
}

/// Return one segment body binding whose alias identity is unique.
///
/// The alias lane is a distinct identity from the stream body's primary
/// object index. Callers use this function only when another native field
/// carries the alias identity and must not silently accept a primary-index
/// collision from a different body.
pub(super) fn unique_segment_body_alias_binding(
    object_index: u32,
    bindings: &[SegmentBodyBinding],
) -> Option<&SegmentBodyBinding> {
    if bindings
        .iter()
        .any(|binding| binding.body_object_index == object_index)
    {
        return None;
    }
    let mut matches = bindings
        .iter()
        .filter(|binding| binding.body_alias_object_index == object_index);
    let binding = matches.next()?;
    matches.next().is_none().then_some(binding)
}

/// Unambiguous terminal status of one segment-bound body image.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct SegmentBodyLineageStatus {
    /// Globally unique status identity.
    pub(crate) id: String,
    /// Segment binding whose alias pair names the body image.
    pub(crate) segment_body_binding: String,
    /// First serialized body identity.
    pub(crate) body_object_index: u32,
    /// Alias identity naming the same body image.
    pub(crate) body_alias_object_index: u32,
    /// Whether the image remains terminal after retained history.
    pub(crate) terminal: bool,
    /// Absolute source offset of the segment binding.
    pub(crate) source_offset: u64,
}

/// Validated link from a segment-index word to a framed OM section.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct SegmentOmLink {
    /// Globally unique link identity.
    pub(super) id: String,
    /// Owning segment-index row.
    pub(super) row: String,
    /// Row word containing the section offset.
    pub(super) slot: SegmentIndexSlot,
    /// Role established by exact class declarations in the pointed registry.
    pub(super) schema_role: OmSchemaRole,
    /// Checked pointed and signature offsets.
    #[serde(flatten)]
    pub(super) location: OmLocation,
}

pub(super) struct BodyLineageInputs<'inputs> {
    pub(super) labels: &'inputs [FeatureOperationLabel],
    pub(super) references: &'inputs [FeatureBodyReference],
    pub(super) data_block_uses: &'inputs [FeatureBodyDataBlockUse],
    pub(super) data_blocks: &'inputs [DataBlock],
    pub(super) booleans: &'inputs [FeatureBooleanOperation],
    pub(super) operands: &'inputs [FeatureOperationBodyOperand],
    pub(super) bindings: &'inputs [SegmentBodyBinding],
    pub(super) inputs: &'inputs [FeatureInputBlock],
}

/// Return body objects whose latest decoded writer is not consumed by a later
/// Boolean, sewing, or trimming operation. Segment-bound bodies exist before
/// the retained history area unless a decoded operation writes them. Primary
/// references from operations with resolved offset-store inputs do not
/// participate in object-identity lineage, including missing or ambiguous
/// body ordinals or duplicate primary-body fields. The label arena is
/// source/newest-first; all history positions below use oldest-first order
/// within each section.
fn terminal_feature_body_indices(
    body_lineage_inputs: &BodyLineageInputs<'_>,
) -> Option<BTreeSet<u32>> {
    let &BodyLineageInputs {
        labels,
        references,
        data_block_uses,
        data_blocks,
        booleans,
        operands,
        bindings,
        inputs,
    } = body_lineage_inputs;

    if labels.iter().any(|label| {
        label.value == "DELETE"
            && !references
                .iter()
                .any(|reference| reference.operation_label == label.id)
    }) {
        return None;
    }

    let offset_store_references = data_block_uses
        .iter()
        .map(|use_| use_.feature_body_reference.as_str())
        .collect::<BTreeSet<_>>();
    let offset_store_operations =
        crate::native::features::feature_input_store_operations(inputs, data_blocks);
    let unique_references = crate::native::features::unique_feature_body_references(references);
    let mut object_references = Vec::new();
    for (_, reference) in unique_references {
        if offset_store_references.contains(reference.id.as_str())
            || offset_store_operations.contains(reference.operation_label.as_str())
        {
            continue;
        }
        object_references.push(reference);
    }
    if object_references.is_empty() && bindings.is_empty() {
        return None;
    }
    let chronological_labels =
        crate::native::features::feature_operation_chronological_labels(labels);
    let positions = chronological_labels
        .iter()
        .enumerate()
        .map(|(position, label)| (label.id.as_str(), position))
        .collect::<BTreeMap<_, _>>();
    let aliases = body_alias_roots(bindings);
    let canonical = |identity: u32| aliases.get(&identity).copied().unwrap_or(identity);
    let segment_boolean_operations = segment_boolean_operation_labels(booleans, data_blocks);
    let operation_kinds = chronological_labels
        .iter()
        .map(|label| (label.id.as_str(), label.value.as_str()))
        .collect::<BTreeMap<_, _>>();
    let mut last_writers = BTreeMap::<u32, Option<usize>>::new();
    for binding in bindings {
        for identity in [binding.body_object_index, binding.body_alias_object_index] {
            last_writers.insert(canonical(identity), None);
        }
    }
    {
        let mut record_writer = |body, position| {
            let writer = last_writers.entry(body).or_default();
            if writer.is_none_or(|writer| writer < position) {
                *writer = Some(position);
            }
        };
        for reference in &object_references {
            let &position = positions.get(reference.operation_label.as_str())?;
            if operation_kinds.get(reference.operation_label.as_str()) == Some(&"DELETE") {
                continue;
            }
            record_writer(canonical(reference.body.value()), position);
        }
        for operation in booleans
            .iter()
            .filter(|operation| segment_boolean_operations.contains(&operation.operation_label))
        {
            let &position = positions.get(operation.operation_label.as_str())?;
            record_writer(canonical(operation.target.token.value()), position);
        }
    }
    let mut consumed = BTreeSet::new();
    for operation in booleans
        .iter()
        .filter(|operation| segment_boolean_operations.contains(&operation.operation_label))
    {
        let &position = positions.get(operation.operation_label.as_str())?;
        for tool in &operation.tools {
            let tool = canonical(tool.token.value());
            if last_writers
                .get(&tool)
                .is_some_and(|writer| writer.is_none_or(|writer| writer < position))
            {
                consumed.insert(tool);
            }
        }
    }
    for reference in &object_references {
        if operation_kinds.get(reference.operation_label.as_str()) == Some(&"DELETE") {
            let &position = positions.get(reference.operation_label.as_str())?;
            let body = canonical(reference.body.value());
            if last_writers
                .get(&body)
                .is_some_and(|writer| writer.is_none_or(|writer| writer < position))
            {
                consumed.insert(body);
            }
        }
    }
    for operand in operands {
        // Offset-store operands use the operation-body namespace, even when
        // their serialized index happens to equal a segment-body identity.
        // Only the resolved segment-binding lane can consume a segment image.
        if operand.segment_body_bindings.is_empty()
            || !matches!(
                operation_kinds.get(operand.operation_label.as_str()),
                Some(&("SEW" | "TRIM BODY"))
            )
        {
            continue;
        }
        let &position = positions.get(operand.operation_label.as_str())?;
        let body = canonical(operand.operand.atom.value());
        if last_writers
            .get(&body)
            .is_some_and(|writer| writer.is_none_or(|writer| writer < position))
        {
            consumed.insert(body);
        }
    }
    let mut terminal = BTreeSet::new();
    for identity in object_references
        .iter()
        .map(|reference| reference.body.value())
        .chain(
            bindings
                .iter()
                .flat_map(|binding| [binding.body_object_index, binding.body_alias_object_index]),
        )
    {
        let root = canonical(identity);
        if !last_writers.contains_key(&root) || consumed.contains(&root) {
            continue;
        }

        terminal.insert(identity);
    }
    Some(terminal)
}

/// Resolve one atomic terminal status for every segment-bound body image.
pub(super) fn segment_body_lineage_statuses(
    body_lineage_inputs: &BodyLineageInputs<'_>,
) -> Option<Vec<SegmentBodyLineageStatus>> {
    let terminal = terminal_feature_body_indices(body_lineage_inputs)?;
    let mut output = Vec::new();
    for binding in body_lineage_inputs.bindings {
        let statuses = [binding.body_object_index, binding.body_alias_object_index]
            .map(|identity| terminal.contains(&identity));
        if statuses[0] != statuses[1] {
            return None;
        }
        let key = binding
            .id
            .rsplit_once('#')
            .map_or(binding.id.as_str(), |(_, key)| key);
        output.push(SegmentBodyLineageStatus {
            id: format!("nx:segment-body-lineage:status#{key}"),
            segment_body_binding: binding.id.clone(),
            body_object_index: binding.body_object_index,
            body_alias_object_index: binding.body_alias_object_index,
            terminal: statuses[0],
            source_offset: binding.source_offset,
        });
    }
    Some(output)
}

/// Namespace proof for one Boolean's target and ordered tool participants.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum BooleanOffsetStoreResolution {
    /// No participant ordinal occurs in an offset-only data block.
    None,
    /// Every participant resolves to one block in one offset store.
    Complete(BTreeMap<u32, String>),
    /// At least one participant has offset-store evidence, but the complete
    /// one-store relation is not proven.
    Unresolved,
}

/// Classify one Boolean participant set before applying any integer identity.
/// A partial, duplicate, or cross-store offset-store relation is unresolved;
/// it must not fall back to a segment-body alias with the same integer.
pub(super) fn boolean_offset_store_resolution(
    operation: &FeatureBooleanOperation,
    data_blocks: &[DataBlock],
) -> BooleanOffsetStoreResolution {
    let participant_count = operation.tools.len() + 1;
    let participants = std::iter::once(operation.target.token.value())
        .chain(operation.tools.iter().map(|token| token.token.value()));
    let mut has_offset_store_evidence = false;
    let mut resolved_count = 0usize;
    let mut section_ordinal = None;
    let mut columns = BTreeMap::new();
    for block in data_blocks
        .iter()
        .filter(|block| block.role == DataBlockRole::Column)
    {
        columns
            .entry(block.block_ordinal)
            .and_modify(|entry| *entry = None)
            .or_insert(Some(block));
    }
    let mut complete = BTreeMap::new();
    for object_index in participants {
        let Some(block) = columns.get(&object_index) else {
            continue;
        };
        let Some(block) = block else {
            return BooleanOffsetStoreResolution::Unresolved;
        };
        complete.insert(object_index, block.id.clone());
        has_offset_store_evidence = true;
        if section_ordinal.is_some_and(|section| section != block.section_ordinal) {
            return BooleanOffsetStoreResolution::Unresolved;
        }
        section_ordinal = Some(block.section_ordinal);
        resolved_count += 1;
    }
    if !has_offset_store_evidence {
        return BooleanOffsetStoreResolution::None;
    }
    if resolved_count != participant_count {
        return BooleanOffsetStoreResolution::Unresolved;
    }
    BooleanOffsetStoreResolution::Complete(complete)
}

/// Return Boolean operations that are safe to treat as segment-object
/// lineage. Complete offset-store selections and unresolved offset-store
/// candidates have no segment-body effect; integer equality across the two
/// namespaces is not an identity proof. Only operations with no offset-store
/// participant evidence retain the native Boolean lineage rules.
fn segment_boolean_operation_labels(
    booleans: &[FeatureBooleanOperation],
    data_blocks: &[DataBlock],
) -> BTreeSet<String> {
    let mut labels = BTreeSet::new();

    for operation in booleans {
        if !matches!(
            boolean_offset_store_resolution(operation, data_blocks),
            BooleanOffsetStoreResolution::None
        ) {
            continue;
        }
        labels.insert(operation.operation_label.clone());
    }
    labels
}

/// Map each segment body identity to the smallest identity in its transitive alias component.
pub(super) fn body_alias_roots(bindings: &[SegmentBodyBinding]) -> BTreeMap<u32, u32> {
    let mut adjacency = BTreeMap::<u32, BTreeSet<u32>>::new();
    for binding in bindings {
        adjacency
            .entry(binding.body_object_index)
            .or_default()
            .insert(binding.body_alias_object_index);
        adjacency
            .entry(binding.body_alias_object_index)
            .or_default()
            .insert(binding.body_object_index);
    }
    let mut roots = BTreeMap::new();
    for identity in adjacency.keys().copied() {
        if roots.contains_key(&identity) {
            continue;
        }
        let mut component = BTreeSet::new();
        let mut pending = vec![identity];
        while let Some(member) = pending.pop() {
            if !component.insert(member) {
                continue;
            }
            for neighbor in adjacency.get(&member).into_iter().flatten() {
                if component.contains(neighbor) {
                    continue;
                }
                pending.push(*neighbor);
            }
        }
        let root = component.iter().copied().fold(identity, u32::min);
        for member in component {
            roots.insert(member, root);
        }
    }
    roots
}

/// Resolve segment-index words that point to validated framed OM sections.
pub(super) fn segment_om_links(
    container: &Container,
) -> Result<Vec<SegmentOmLink>, cadmpeg_core::CodecError> {
    let Some((entry, index)) = container.segment_index() else {
        return Ok(Vec::new());
    };
    let entry_offset = entry.file_span().map_or(0, |(offset, _)| offset);
    let sections = container.om_sections()?;
    // Last matching section wins, as in the original reverse lookup.
    let roles: BTreeMap<_, _> = sections
        .iter()
        .filter(|(candidate, _)| candidate.name == entry.name)
        .map(|(_, section)| (section.offset, classify_om_schema_role(section)))
        .collect();
    let role_at = |offset| roles.get(&offset).copied();
    let mut links = Vec::new();
    for (row_ordinal, row) in index.rows().enumerate() {
        for (slot, relative) in [
            (SegmentIndexSlot::TypeCode, row.type_code),
            (SegmentIndexSlot::SubtypeCode, row.subtype_code),
            (SegmentIndexSlot::Value, row.value),
        ] {
            let Ok(relative) = usize::try_from(relative) else {
                continue;
            };
            let Some(relative_u64) = u64::try_from(relative).ok() else {
                continue;
            };
            let separated_marker = match entry_offset.checked_add(relative_u64) {
                Some(offset) => container
                    .bounded_entry_bytes(offset, 4)
                    .is_some_and(|bytes| bytes == [0xc0, 0xd1, 0xf1, 0xed]),
                None => false,
            };
            let (separator_byte_len, schema_role) = if let Some(role) = role_at(relative) {
                (0usize, role)
            } else if separated_marker {
                let Some(offset) = relative.checked_add(4) else {
                    continue;
                };
                let Some(role) = role_at(offset) else {
                    continue;
                };
                (4, role)
            } else {
                continue;
            };
            let Some(location) = entry_offset.checked_add(relative_u64).and_then(|offset| {
                OmLocation::new(offset, u32::try_from(separator_byte_len).ok()?)
            }) else {
                continue;
            };

            links.push(SegmentOmLink {
                id: format!("nx:segment-om-links:link#{}", links.len()),
                row: format!("nx:segment-index:row#{row_ordinal}"),
                slot,
                schema_role,
                location,
            });
        }
    }
    Ok(links)
}

/// Resolve segment-index words that point to validated compressed wrappers.
pub(super) fn segment_stream_links(
    ctx: &DecodeContext<'_>,
    container: &Container,
    streams: &[Stream],
) -> Result<Vec<SegmentStreamLink>, CodecError> {
    let mut links = Vec::new();
    for candidate in segment_stream_candidates(container, streams) {
        let ordinal = links.len();
        let stream_ordinal = u32::try_from(candidate.stream_ordinal)
            .map_err(|_| CodecError::malformed("NX segment stream ordinal overflows u32"))?;
        let wrapper_byte_len = u32::try_from(candidate.wrapper.wrapper_byte_len)
            .map_err(|_| CodecError::malformed("NX segment wrapper size overflows u32"))?;
        let source_offset = u64::try_from(candidate.wrapper.wrapper_offset)
            .map_err(|_| CodecError::malformed("NX segment wrapper offset overflows u64"))?;

        ctx.charge_entities(1, "nx segment stream links")?;

        links.push(SegmentStreamLink {
            id: format!("nx:segment-stream-links:link#{ordinal}"),
            row: candidate.wrapper.row_ordinal,
            slot: candidate.slot,
            stream_ordinal,
            stream_kind: candidate.stream_kind,
            wrapper_byte_len,
            source_offset,
        });
    }
    Ok(links)
}

/// Bind partition and cached-body streams to feature-history body object indices.
pub(super) fn segment_body_bindings(
    ctx: &DecodeContext<'_>,
    container: &Container,
    streams: &[Stream],
) -> Result<Vec<SegmentBodyBinding>, CodecError> {
    let Some((entry, index)) = container.segment_index() else {
        return Ok(Vec::new());
    };
    let entry_offset = entry.file_span().map_or(0, |(offset, _)| offset);
    let word_at = |word: usize| {
        let row = index.row(word / 3)?;
        Some(match word % 3 {
            0 => row.type_code,
            1 => row.subtype_code,
            _ => row.value,
        })
    };
    let mut bindings = Vec::new();
    for (ordinal, candidate) in segment_stream_candidates(container, streams).enumerate() {
        if !matches!(
            candidate.stream_kind,
            crate::parasolid::StreamKind::Partition | crate::parasolid::StreamKind::Plain
        ) {
            continue;
        }
        let slot = match candidate.slot {
            SegmentIndexSlot::TypeCode => 0,
            SegmentIndexSlot::SubtypeCode => 1,
            SegmentIndexSlot::Value => 2,
        };
        let Some(pointer_word) = candidate
            .wrapper
            .row_ordinal
            .checked_mul(3)
            .and_then(|row| row.checked_add(slot))
        else {
            continue;
        };
        let Some(fields) = pointer_word.checked_add(1).and_then(|after| {
            (word_at(after) == Some(0)).then_some((
                word_at(after.checked_add(1)?)?,
                word_at(after.checked_add(2)?)?,
                word_at(after.checked_add(3)?)?,
            ))
        }) else {
            continue;
        };
        let (body_object_index, body_alias_object_index, stream_role) = fields;
        if body_object_index == 0 || body_alias_object_index == 0 {
            continue;
        }
        let Some(source_offset) = pointer_word
            .checked_add(2)
            .and_then(|word| word.checked_mul(4))
            .and_then(|offset| u64::try_from(offset).ok())
            .and_then(|offset| entry_offset.checked_add(offset))
        else {
            continue;
        };
        let stream_ordinal = u32::try_from(candidate.stream_ordinal)
            .map_err(|_| CodecError::malformed("NX segment stream ordinal overflows u32"))?;

        ctx.charge_entities(1, "nx segment body bindings")?;

        bindings.push(SegmentBodyBinding {
            id: format!("nx:segment-body-bindings:binding#{ordinal}"),
            stream_link: format!("nx:segment-stream-links:link#{ordinal}"),
            stream_ordinal,
            stream_kind: candidate.stream_kind,
            body_object_index,
            body_alias_object_index,
            stream_role,
            source_offset,
        });
    }
    Ok(bindings)
}

#[cfg(test)]
mod tests {
    use crate::test_support::test_bytes::zlib_compress_at_level;
    use cadmpeg_core::bytes::find;
    #[test]
    fn segment_alias_lineage_admits_bindings_without_history() {
        let bindings = [binding(0, 10, 11)];
        let admitted = super::segment_body_lineage_statuses(&lineage_inputs(&[], &bindings))
            .expect("admitted segment alias lineage");
        assert_eq!(admitted.len(), 1);
    }

    use crate::test_support::test_om::segment_body_binding_payload;
    use crate::test_support::test_om::segment_body_binding_repeated_link_payload;
    use crate::test_support::test_om::segment_extended_wrapper_payload;
    use crate::test_support::test_om::segment_index_payload;
    use crate::test_support::test_om::segment_om_payload;
    use crate::test_support::test_om::segment_stream_payload;
    use crate::test_support::test_om::size_framed_om_section;
    use crate::test_support::test_prt::ug_part_prt;
    use crate::test_support::{decode_prt, nx_arena};
    use cadmpeg_core::decode::test_support::with_decode_context_over;
    use cadmpeg_core::decode::{DecodeContext, ResourceDimension};

    use crate::native::features::{
        FeatureBodyReference, FeatureBooleanKind, FeatureBooleanOperation,
        FeatureOperationBodyOperand, FeatureOperationLabel,
    };
    use crate::native::om::{DataBlock, DataBlockRole, OmSchemaRole};

    /// Scan `file` and give the route the context that admitted it.
    fn with_scanned_part<T>(
        file: &[u8],
        f: impl FnOnce(&DecodeContext<'_>, crate::decode::Scan<'_>) -> T,
    ) -> T {
        with_decode_context_over(
            file,
            |_| {},
            |ctx| {
                let root = cadmpeg_core::decode::View::over_retained(file);
                let scan = crate::decode::scan(ctx, root).expect("valid segment container");
                f(ctx, scan)
            },
        )
    }

    #[track_caller]
    fn assert_entity_refusal(
        max_entities: u64,
        operation: &str,
        route: impl FnOnce(&DecodeContext<'_>) -> Result<(), cadmpeg_core::CodecError>,
    ) {
        let error = with_decode_context_over(
            &[],
            |policy| {
                policy.limits.max_entities = max_entities;
            },
            route,
        )
        .expect_err("the native rows exceed the entity limit");
        assert!(
            matches!(
                &error,
                cadmpeg_core::CodecError::ResourceLimit(limit)
                    if limit.dimension == ResourceDimension::Entities
                        && limit.operation == operation
            ),
            "{error:?}"
        );
    }

    /// Decode one `UG_PART` segment index whose only OM section is `section`.
    #[track_caller]
    fn decode_indexed_om_role(section: &[u8]) -> OmSchemaRole {
        let mut payload = Vec::new();
        for word in [32u32, 9, 11, 1, 1, 24] {
            payload.extend_from_slice(&word.to_le_bytes());
        }
        payload.resize(32, 0);
        payload.extend_from_slice(section);
        let result = decode_prt(ug_part_prt(payload));
        let links = nx_arena::<super::SegmentOmLink>(result.ir(), "segment_om_links");
        assert_eq!(links.len(), 1);
        links[0].schema_role
    }

    fn field_declaration_position(section: &[u8]) -> usize {
        find(section, b"m_target").expect("field declaration")
    }

    /// Splice one class declaration into `section` and restate its length.
    fn declare_class(section: &mut Vec<u8>, insertion: usize, name: &[u8]) {
        let mut declaration = Vec::with_capacity(name.len() + 2);
        declaration.push(u8::try_from(name.len() + 1).expect("fixture value fits u8"));
        declaration.extend_from_slice(name);
        declaration.push(0xa1);
        section.splice(insertion..insertion, declaration);
        let payload_len = u32::try_from(section.len() - 16).expect("synthetic OM section length");
        section[8..12].copy_from_slice(&payload_len.to_be_bytes());
    }

    /// Decode a part with one cached body stream of `kind` and check its binding.
    #[track_caller]
    fn decode_cached_body_binding(kind: &str) -> super::SegmentBodyBinding {
        let result = decode_prt(ug_part_prt(segment_body_binding_payload(kind)));
        let mut bindings =
            nx_arena::<super::SegmentBodyBinding>(result.ir(), "segment_body_bindings");
        assert_eq!(bindings.len(), 1);
        assert_eq!(bindings[0].stream_ordinal, 0);
        assert_eq!(bindings[0].stream_kind.label(), kind);
        assert_eq!(bindings[0].body_object_index, 94);
        assert_eq!(bindings[0].body_alias_object_index, 150);
        assert_eq!(bindings[0].stream_role, 19);
        bindings.remove(0)
    }

    fn operation_label(id: &str, value: &str) -> FeatureOperationLabel {
        FeatureOperationLabel {
            id: id.to_string(),
            section_link: "history#0".to_string(),
            ordinal: 0,
            value: value.to_string(),
            objects: crate::om::header_references::HeaderReferences([None; 4]),
            stable_identity: None,
            source_offset: 0,
        }
    }

    fn numbered_label(ordinal: u32, value: &str, source_offset: u64) -> FeatureOperationLabel {
        FeatureOperationLabel {
            ordinal,
            source_offset,
            ..operation_label(&format!("operation#{ordinal}"), value)
        }
    }

    fn body_reference(operation: &str, body: u32, source_offset: u64) -> FeatureBodyReference {
        FeatureBodyReference {
            ordinal: None,
            id: format!("reference#{body}"),
            operation_label: operation.to_string(),
            body: crate::om::reference_index::FeatureReferenceToken::from_wire(
                body,
                &[u8::try_from(body).expect("fixture value fits u8")],
            )
            .unwrap(),
            source_offset,
        }
    }

    /// The writer of body 10 by operation `ordinal`.
    fn numbered_body_10_reference(ordinal: u32) -> FeatureBodyReference {
        FeatureBodyReference {
            id: format!("reference#{ordinal}"),
            ..body_reference(&format!("operation#{ordinal}"), 10, u64::from(ordinal))
        }
    }

    fn binding(ordinal: u32, body: u32, alias: u32) -> super::SegmentBodyBinding {
        super::SegmentBodyBinding {
            id: format!("binding#{ordinal}"),
            stream_link: format!("stream#{ordinal}"),
            stream_ordinal: ordinal,
            stream_kind: crate::parasolid::StreamKind::Partition,
            body_object_index: body,
            body_alias_object_index: alias,
            stream_role: 19,
            source_offset: u64::from(ordinal),
        }
    }

    fn unite(id: &str, operation: &str, target: u32, tools: &[u32]) -> FeatureBooleanOperation {
        FeatureBooleanOperation {
            id: id.to_string(),
            operation_label: operation.to_string(),
            kind: FeatureBooleanKind::Unite,
            target: crate::test_support::native_references::boolean_reference(target, 0),
            tools: tools
                .iter()
                .map(|&tool| crate::test_support::native_references::boolean_reference(tool, 0))
                .collect(),
            source_offset: 0,
        }
    }

    /// A unite whose target and record sit at the offset of its operation.
    fn numbered_unite(ordinal: u32, target: u32, tools: &[u32]) -> FeatureBooleanOperation {
        FeatureBooleanOperation {
            target: crate::test_support::native_references::boolean_reference(
                target,
                u64::from(ordinal),
            ),
            source_offset: u64::from(ordinal),
            ..unite(
                &format!("boolean#{ordinal}"),
                &format!("operation#{ordinal}"),
                target,
                tools,
            )
        }
    }

    fn offset_store_block(id: &str, block_ordinal: u32) -> DataBlock {
        DataBlock {
            id: id.to_string(),
            section_ordinal: 3,
            block_ordinal,
            role: DataBlockRole::Column,
            section_offset: 0,
            byte_len: 0,
            sha256: cadmpeg_ir::hash::digest::Sha256Digest::digest(&[]),
            stable_identity: None,
            source_entry: String::new(),
            source_offset: 0,
        }
    }

    /// Operand 30 of body 10 in `operation#0`.
    fn body_operand(
        operand_data_block: Option<&str>,
        segment_body_bindings: &[&str],
    ) -> FeatureOperationBodyOperand {
        FeatureOperationBodyOperand {
            id: "operand#0".to_string(),
            operation_label: "operation#0".to_string(),
            body_object_index: 10,
            body_reference_ordinal: 0,
            ordinal: 0,
            operand: crate::om::compact::LocatedCompactIndex {
                atom: crate::om::compact::CompactIndexAtom::from_wire(30, &[30]).unwrap(),
                offset: 0,
            },
            operand_data_block: operand_data_block.map(str::to_string),
            segment_body_bindings: segment_body_bindings
                .iter()
                .map(|&binding| binding.to_string())
                .collect(),
        }
    }

    fn lineage_inputs<'a>(
        labels: &'a [FeatureOperationLabel],
        bindings: &'a [super::SegmentBodyBinding],
    ) -> super::BodyLineageInputs<'a> {
        super::BodyLineageInputs {
            labels,
            references: &[],
            data_block_uses: &[],
            data_blocks: &[],
            booleans: &[],
            operands: &[],
            bindings,
            inputs: &[],
        }
    }

    #[track_caller]
    fn assert_terminal_bodies(inputs: &super::BodyLineageInputs<'_>, expected: &[u32]) {
        assert_eq!(
            super::terminal_feature_body_indices(inputs),
            Some(expected.iter().copied().collect())
        );
    }

    #[track_caller]
    fn admitted_statuses(
        inputs: &super::BodyLineageInputs<'_>,
    ) -> Vec<super::SegmentBodyLineageStatus> {
        super::segment_body_lineage_statuses(inputs).expect("admitted segment lineage statuses")
    }

    /// A boolean over blocks of the offset store consumes no segment body.
    #[track_caller]
    fn assert_offset_store_boolean_is_ignored(boolean_id: &str, blocks: &[DataBlock]) {
        let operation_id = "nx:feature-history:operation-label#section-boolean";
        let labels = [operation_label(operation_id, "UNITE")];
        let booleans = [unite(boolean_id, operation_id, 11, &[21])];
        let bindings = [binding(0, 10, 11), binding(1, 20, 21)];

        assert_terminal_bodies(
            &super::BodyLineageInputs {
                data_blocks: blocks,
                booleans: &booleans,
                ..lineage_inputs(&labels, &bindings)
            },
            &[10, 11, 20, 21],
        );
    }

    #[test]
    fn decode_retains_ordered_ug_part_segment_index_rows() {
        let result = decode_prt(ug_part_prt(segment_index_payload()));
        let rows = nx_arena::<super::SegmentIndexRow>(result.ir(), "segment_index_rows");
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].ordinal, 0);
        assert_eq!(rows[1].value, 28);
        assert_eq!(rows[1].source_entry, "/Root/UG_PART/UG_PART");
        assert_eq!(rows[1].source_offset, rows[0].source_offset + 12);
    }

    #[test]
    fn segment_index_rows_refuse_entity_limit_before_record_allocation() {
        let file = ug_part_prt(segment_index_payload());
        let container = crate::container::scan_bytes(file).expect("valid segment-index container");

        assert_entity_refusal(1, "nx segment index rows", |ctx| {
            super::segment_index_rows(ctx, &container).map(drop)
        });
    }

    #[test]
    fn decode_links_segment_index_word_to_validated_stream_wrapper() {
        let result = decode_prt(ug_part_prt(segment_stream_payload()));
        let links = nx_arena::<super::SegmentStreamLink>(result.ir(), "segment_stream_links");
        assert_eq!(links.len(), 1);
        assert_eq!(links[0].row, 0);
        assert_eq!(links[0].slot, super::SegmentIndexSlot::TypeCode);
        assert_eq!(links[0].stream_ordinal, 0);
        assert_eq!(links[0].stream_kind.label(), "deltas");
        assert_eq!(links[0].wrapper_byte_len, 8);
    }

    #[test]
    fn unresolved_wrapper_does_not_link_a_nearby_structural_member() {
        let expanded = crate::test_support::test_streams::primary_point_stream();
        let member = zlib_compress_at_level(&expanded, 6);
        for (fixed_len, code, version) in [(33, 37_u32, 4_u16), (45, 45, 5), (57, 61, 4)] {
            let mut payload = vec![0; 32 + fixed_len + 4];
            for (at, word) in [(0, 32_u32), (4, 9), (8, 11), (12, 1), (16, 1), (20, 24)] {
                payload[at..at + 4].copy_from_slice(&word.to_le_bytes());
            }
            payload[32..36].copy_from_slice(&0xc000_0000_u32.to_le_bytes());
            let length = u32::try_from(member.len()).unwrap().to_le_bytes();
            payload[36..40].copy_from_slice(&length);
            payload[40..44].copy_from_slice(&code.to_le_bytes());
            payload[44..46].copy_from_slice(&version.to_le_bytes());
            if fixed_len == 45 {
                payload[46..50].copy_from_slice(&length);
            }
            payload.extend_from_slice(&member);
            with_scanned_part(&ug_part_prt(payload), |ctx, scan| {
                let wrapper = scan.container.segment_stream_wrappers().next().unwrap();
                assert_eq!(scan.streams.len(), 1);
                assert_eq!(scan.streams[0].file_offset, wrapper.zlib_offset + 4);
                assert_eq!(scan.streams[0].inflated, expanded);
                assert!(
                    super::segment_stream_links(ctx, &scan.container, &scan.streams)
                        .unwrap()
                        .is_empty()
                );
            });
        }
    }

    #[test]
    fn segment_stream_links_require_the_wrapper_member_extent() {
        let file = ug_part_prt(segment_stream_payload());
        with_scanned_part(&file, |ctx, mut scan| {
            assert_eq!(
                super::segment_stream_links(ctx, &scan.container, &scan.streams)
                    .unwrap()
                    .len(),
                1
            );
            scan.streams[0].consumed += 1;
            assert!(
                super::segment_stream_links(ctx, &scan.container, &scan.streams)
                    .unwrap()
                    .is_empty()
            );
        });
    }

    #[test]
    fn segment_stream_links_refuse_entity_limit() {
        let file = ug_part_prt(segment_stream_payload());
        with_scanned_part(&file, |_, scan| {
            assert_entity_refusal(0, "nx segment stream links", |ctx| {
                super::segment_stream_links(ctx, &scan.container, &scan.streams).map(drop)
            });
        });
    }

    #[test]
    fn decode_binds_segment_body_object_index_to_partition_stream() {
        let binding = decode_cached_body_binding("partition");
        assert_eq!(binding.source_offset, 108);
    }

    #[test]
    fn segment_body_bindings_refuse_entity_limit_before_record_allocation() {
        let file = ug_part_prt(segment_body_binding_payload("partition"));
        with_scanned_part(&file, |_, scan| {
            assert_entity_refusal(0, "nx segment body bindings", |ctx| {
                super::segment_body_bindings(ctx, &scan.container, &scan.streams).map(drop)
            });
        });
    }

    #[test]
    fn decode_binds_segment_body_object_index_to_plain_cached_body_stream() {
        decode_cached_body_binding("plain");
    }

    #[test]
    fn decode_binds_plain_body_through_version_four_57_byte_wrapper() {
        let mut payload = segment_body_binding_payload("plain");
        let compressed = payload.split_off(72);
        payload[64..68].copy_from_slice(&0xc000_0000_u32.to_le_bytes());
        payload.extend_from_slice(&61_u32.to_le_bytes());
        payload.extend_from_slice(&4_u16.to_le_bytes());
        payload.resize(64 + 57, 0);
        payload.extend_from_slice(&compressed);
        let result = decode_prt(ug_part_prt(payload));
        let links = nx_arena::<super::SegmentStreamLink>(result.ir(), "segment_stream_links");
        let bindings = nx_arena::<super::SegmentBodyBinding>(result.ir(), "segment_body_bindings");
        assert_eq!(links.len(), 1);
        assert_eq!(links[0].wrapper_byte_len, 57);
        assert_eq!(bindings.len(), 1);
        assert_eq!(bindings[0].body_object_index, 94);
        assert_eq!(bindings[0].body_alias_object_index, 150);
        assert_eq!(bindings[0].stream_role, 19);
    }

    #[test]
    fn decode_assigns_distinct_binding_ids_to_repeated_stream_links() {
        let result = decode_prt(ug_part_prt(segment_body_binding_repeated_link_payload()));
        let links = nx_arena::<super::SegmentStreamLink>(result.ir(), "segment_stream_links");
        assert_eq!(links.len(), 2);
        assert_eq!(links[0].stream_ordinal, links[1].stream_ordinal);
        let bindings = nx_arena::<super::SegmentBodyBinding>(result.ir(), "segment_body_bindings");
        assert_eq!(bindings.len(), 2);
        assert_eq!(bindings[0].id, "nx:segment-body-bindings:binding#0");
        assert_eq!(bindings[1].id, "nx:segment-body-bindings:binding#1");
        assert_eq!(bindings[0].stream_link, links[0].id);
        assert_eq!(bindings[1].stream_link, links[1].id);
    }

    #[test]
    fn decode_links_extended_partition_wrapper_and_body_identity() {
        let result = decode_prt(ug_part_prt(segment_extended_wrapper_payload()));
        let links = nx_arena::<super::SegmentStreamLink>(result.ir(), "segment_stream_links");
        assert_eq!(links.len(), 1);
        assert_eq!(links[0].wrapper_byte_len, 38);
        let bindings = nx_arena::<super::SegmentBodyBinding>(result.ir(), "segment_body_bindings");
        assert_eq!(bindings.len(), 1);
        assert_eq!(bindings[0].body_object_index, 94);
        assert_eq!(bindings[0].body_alias_object_index, 150);
        assert_eq!(bindings[0].stream_role, 19);
    }

    #[test]
    fn decode_links_segment_index_words_to_direct_and_separated_om_sections() {
        for (separated, expected_separator) in [(false, 0), (true, 4)] {
            let result = decode_prt(ug_part_prt(segment_om_payload(separated)));
            let links = nx_arena::<super::SegmentOmLink>(result.ir(), "segment_om_links");
            assert_eq!(links.len(), 1);
            assert_eq!(links[0].row, "nx:segment-index:row#0");
            assert_eq!(links[0].slot, super::SegmentIndexSlot::TypeCode);
            assert_eq!(links[0].schema_role, OmSchemaRole::FeatureHistory);
            assert_eq!(links[0].location.separator_byte_len(), expected_separator);
            assert_eq!(
                links[0].location.section_offset(),
                links[0].location.source_offset() + u64::from(expected_separator)
            );
        }
    }

    #[test]
    fn decode_marks_multi_role_om_registry_ambiguous() {
        let mut section = size_framed_om_section();
        let insertion = field_declaration_position(&section);
        declare_class(&mut section, insertion, b"UGS::EXP_expression");
        assert_eq!(decode_indexed_om_role(&section), OmSchemaRole::Ambiguous);
    }

    #[test]
    fn decode_uses_specialized_role_when_registry_also_declares_audit_class() {
        let mut section = size_framed_om_section();
        let insertion = field_declaration_position(&section);
        declare_class(&mut section, insertion, b"UGS::OM::SaveAuditTrail");
        assert_eq!(
            decode_indexed_om_role(&section),
            OmSchemaRole::FeatureHistory
        );
    }

    #[test]
    fn decode_classifies_assembly_registry_with_common_audit_class() {
        let mut section = size_framed_om_section();
        let old = b"UGS::FEATURE_RECORD";
        let instance = b"UGS::OCC_instance";
        let start = find(&section, old).unwrap();
        section[start - 1] = u8::try_from(instance.len() + 1).unwrap();
        section.splice(start..start + old.len(), instance.iter().copied());
        let insertion = field_declaration_position(&section) - 1;
        declare_class(&mut section, insertion, b"UGS::OM::SaveAuditTrail");
        let sections = crate::om::sections(&section).unwrap();
        for name in ["UGS::OCC_instance", "UGS::OM::SaveAuditTrail"] {
            assert!(sections[0].types.iter().any(|class| class.name == name));
        }
        assert_eq!(decode_indexed_om_role(&section), OmSchemaRole::Assembly);
    }

    #[test]
    fn feature_body_lineage_excludes_tools_consumed_after_their_latest_writer() {
        let label = |ordinal: u32, value| numbered_label(ordinal, value, 2 - u64::from(ordinal));
        let labels = [label(2, "UNITE"), label(1, "EXTRUDE"), label(0, "EXTRUDE")];
        let references = [
            body_reference("operation#0", 10, 0),
            body_reference("operation#1", 20, 0),
        ];
        let booleans = [unite("boolean#0", "operation#2", 10, &[20])];

        assert_terminal_bodies(
            &super::BodyLineageInputs {
                references: &references,
                booleans: &booleans,
                ..lineage_inputs(&labels, &[])
            },
            &[10],
        );
    }

    #[test]
    fn later_boolean_target_write_supersedes_earlier_consumption() {
        let label = |ordinal: u32| numbered_label(ordinal, "UNITE", 1 - u64::from(ordinal));
        let labels = [label(1), label(0)];
        let booleans = [numbered_unite(0, 20, &[10]), numbered_unite(1, 10, &[20])];
        let bindings = [binding(0, 10, 11), binding(1, 20, 21)];

        assert_terminal_bodies(
            &super::BodyLineageInputs {
                booleans: &booleans,
                ..lineage_inputs(&labels, &bindings)
            },
            &[10, 11],
        );
    }

    #[test]
    fn latest_writer_is_selected_across_primary_and_boolean_sources() {
        let label = |ordinal: u32, value| numbered_label(ordinal, value, u64::from(ordinal));
        let labels = [label(2, "EXTRUDE"), label(1, "UNITE"), label(0, "UNITE")];
        let references = [body_reference("operation#2", 10, 2)];
        let booleans = [numbered_unite(0, 10, &[]), numbered_unite(1, 20, &[10])];
        let bindings = [binding(0, 10, 11), binding(1, 20, 21)];

        assert_terminal_bodies(
            &super::BodyLineageInputs {
                references: &references,
                booleans: &booleans,
                ..lineage_inputs(&labels, &bindings)
            },
            &[10, 11, 20, 21],
        );
    }

    #[test]
    fn feature_body_lineage_consumes_delete_body_references() {
        let labels = [operation_label("operation#delete", "DELETE")];
        let references = [body_reference("operation#delete", 10, 0)];
        let bindings = [binding(0, 10, 11)];

        assert_terminal_bodies(
            &super::BodyLineageInputs {
                references: &references,
                ..lineage_inputs(&labels, &bindings)
            },
            &[],
        );
    }

    #[test]
    fn feature_body_lineage_ignores_ambiguous_primary_body_fields() {
        let labels = [operation_label("operation#delete", "DELETE")];
        let references = [
            body_reference(&labels[0].id, 10, 0),
            body_reference(&labels[0].id, 20, 1),
        ];
        let bindings = [binding(0, 10, 11), binding(1, 20, 21)];

        assert_terminal_bodies(
            &super::BodyLineageInputs {
                references: &references,
                ..lineage_inputs(&labels, &bindings)
            },
            &[10, 11, 20, 21],
        );
    }

    #[test]
    fn delete_only_history_distinguishes_consumed_and_terminal_images() {
        let labels = [operation_label("operation#delete", "DELETE")];
        let references = [body_reference(&labels[0].id, 10, 0)];
        let bindings = [binding(0, 10, 11), binding(1, 20, 21)];

        assert!(
            super::segment_body_lineage_statuses(&lineage_inputs(&labels, &bindings)).is_none()
        );

        let statuses = admitted_statuses(&super::BodyLineageInputs {
            references: &references,
            ..lineage_inputs(&labels, &bindings)
        });
        assert_eq!(statuses.len(), 2);
        assert!(!statuses[0].terminal);
        assert!(statuses[1].terminal);
    }

    #[test]
    fn feature_body_lineage_excludes_offset_store_reference_collisions() {
        use crate::native::features::FeatureBodyDataBlockUse;

        let labels = [operation_label("operation#delete", "DELETE")];
        let references = [body_reference("operation#delete", 11, 0)];
        let data_block_uses = [FeatureBodyDataBlockUse {
            id: "data-block-use#11".to_string(),
            feature_body_reference: references[0].id.clone(),
            data_block: "block#11".to_string(),
        }];
        let bindings = [binding(0, 10, 11)];

        let statuses = admitted_statuses(&super::BodyLineageInputs {
            references: &references,
            data_block_uses: &data_block_uses,
            ..lineage_inputs(&labels, &bindings)
        });
        assert_eq!(statuses.len(), 1);
        assert!(statuses[0].terminal);
    }

    #[test]
    fn feature_body_lineage_excludes_missing_offset_store_ordinal_collisions() {
        use crate::native::features::FeatureInputBlock;

        let labels = [operation_label("operation#delete", "DELETE")];
        let references = [body_reference("operation#delete", 11, 0)];
        let inputs = [FeatureInputBlock {
            id: "input#3".to_string(),
            operation_label: "operation#delete".to_string(),
            input_slot: crate::om::header_references::HeaderSlot::Zero,
            object: crate::om::reference_index::FeatureReferenceToken::from_wire(3, &[3]).unwrap(),
            data_block: "block#3".to_string(),
            source_offset: 0,
        }];
        let blocks = [offset_store_block("block#3", 3)];
        let bindings = [binding(0, 10, 11)];

        let statuses = admitted_statuses(&super::BodyLineageInputs {
            references: &references,
            data_blocks: &blocks,
            inputs: &inputs,
            ..lineage_inputs(&labels, &bindings)
        });
        assert_eq!(statuses.len(), 1);
        assert!(statuses[0].terminal);
    }

    #[test]
    fn feature_body_lineage_ignores_complete_offset_store_boolean_collisions() {
        let block =
            |ordinal| offset_store_block(&format!("nx:om-data-blocks-3:block#{ordinal}"), ordinal);
        assert_offset_store_boolean_is_ignored("boolean#offset-store", &[block(11), block(21)]);
    }

    #[test]
    fn feature_body_lineage_ignores_unresolved_offset_store_boolean_collisions() {
        assert_offset_store_boolean_is_ignored(
            "boolean#unresolved-offset-store",
            &[offset_store_block("nx:om-data-blocks-3:block#11", 11)],
        );
    }

    #[test]
    fn feature_body_lineage_allows_a_writer_after_delete() {
        let label = |ordinal: u32, value| numbered_label(ordinal, value, u64::from(ordinal));
        // Feature-history labels are newest-first within one section. The raw
        // order places the later writer before the earlier delete.
        let labels = [label(0, "EXTRUDE"), label(1, "DELETE")];
        let references = [numbered_body_10_reference(0), numbered_body_10_reference(1)];
        let bindings = [binding(0, 10, 11)];

        assert_terminal_bodies(
            &super::BodyLineageInputs {
                references: &references,
                ..lineage_inputs(&labels, &bindings)
            },
            &[10, 11],
        );
    }

    #[test]
    fn feature_body_lineage_consumes_a_writer_before_a_delete_in_raw_order() {
        let label = |ordinal: u32, value| numbered_label(ordinal, value, u64::from(ordinal));
        // The raw order is newest-first, so this encodes a writer followed by
        // a delete in chronological history.
        let labels = [label(0, "DELETE"), label(1, "EXTRUDE")];
        let references = [numbered_body_10_reference(0), numbered_body_10_reference(1)];
        let bindings = [binding(0, 10, 11)];

        assert_terminal_bodies(
            &super::BodyLineageInputs {
                references: &references,
                ..lineage_inputs(&labels, &bindings)
            },
            &[],
        );
    }

    #[test]
    fn feature_body_lineage_continues_across_ordered_history_sections() {
        let labels = [
            operation_label("operation#early", "EXTRUDE"),
            FeatureOperationLabel {
                section_link: "history#1".to_string(),
                ..operation_label("operation#late", "UNITE")
            },
        ];
        let references = [body_reference("operation#early", 20, 0)];
        let booleans = [FeatureBooleanOperation {
            target: crate::test_support::native_references::boolean_reference(10, 1),
            tools: vec![crate::test_support::native_references::boolean_reference(
                20, 1,
            )],
            source_offset: 1,
            ..unite("boolean#0", "operation#late", 10, &[20])
        }];

        assert_terminal_bodies(
            &super::BodyLineageInputs {
                references: &references,
                booleans: &booleans,
                ..lineage_inputs(&labels, &[])
            },
            &[],
        );
    }

    #[test]
    fn feature_body_lineage_treats_segment_tuple_indices_as_one_identity() {
        let label = |ordinal: u32, value| numbered_label(ordinal, value, 1 - u64::from(ordinal));
        let labels = [label(1, "UNITE"), label(0, "EXTRUDE")];
        let references = [FeatureBodyReference {
            ordinal: None,
            id: "reference#150".to_string(),
            operation_label: "operation#0".to_string(),
            body: crate::om::reference_index::FeatureReferenceToken::from_wire(150, &[0x80, 150])
                .unwrap(),
            source_offset: 0,
        }];
        let booleans = [unite("boolean#0", "operation#1", 10, &[94])];
        let bindings = [binding(0, 94, 150)];

        assert_terminal_bodies(
            &super::BodyLineageInputs {
                references: &references,
                booleans: &booleans,
                ..lineage_inputs(&labels, &bindings)
            },
            &[],
        );
    }

    #[test]
    fn feature_body_lineage_consumes_segment_bound_sew_operands() {
        let labels = [operation_label("operation#0", "SEW")];
        let bindings = [super::SegmentBodyBinding {
            stream_role: 0,
            ..binding(0, 20, 30)
        }];
        let operands = [body_operand(None, &["binding#0"])];
        assert_terminal_bodies(
            &super::BodyLineageInputs {
                operands: &operands,
                ..lineage_inputs(&labels, &bindings)
            },
            &[],
        );
    }

    #[test]
    fn feature_body_lineage_ignores_offset_store_operands() {
        let labels = [operation_label("operation#0", "TRIM BODY")];
        let bindings = [super::SegmentBodyBinding {
            stream_role: 0,
            ..binding(0, 20, 30)
        }];
        let operands = [body_operand(Some("data-block#0"), &[])];
        assert_terminal_bodies(
            &super::BodyLineageInputs {
                operands: &operands,
                ..lineage_inputs(&labels, &bindings)
            },
            &[20, 30],
        );
    }
}
