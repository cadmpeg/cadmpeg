// SPDX-License-Identifier: Apache-2.0
//! Exact source framing and complete native Pipe binding.

use super::point_data::exact_point_data_construction;
use super::shared_frames::{
    exact_fixed_scalar, extrude_operation_at, marked_record_reference, MARKED_REFERENCE_LEN,
};
use crate::bytes::{local_reference_target, typed_local_reference_target};
use crate::container::ContainerScan;
use crate::design::decode::meta::{
    metadata_for_bulk_stream, scan_design_primary_frames, DesignPrimaryFrame,
};
use crate::ids::design_segment;
use crate::layout::fixed_pipe_operation_prefix as compact;
use crate::layout::legacy_pipe_operation_prefix as legacy;
use crate::layout::pipe_section_frame as section_frame;
use crate::metastream::IndexedRecordOffsets;
use crate::records::decal::DesignRecordHeader;
use crate::records::entity_header::SegmentType;
use crate::records::feature::path_features::pipe::{self, PipeIndex};
use crate::records::feature::path_features::{
    DesignPipeConstruction, DesignPipePointSelection, DesignPipeSection, TYPED_REFERENCE_GROWTH,
};
use crate::records::feature::scope::{
    DesignFeatureKind, DesignParameterScope, DesignScopePayloadMut,
};
use crate::records::feature::work_geometry::DesignWorkPointConstruction;
use crate::records::parameters::DesignParameterOwner;
use crate::records::topology::construction::DesignConstructionOperandGroup;
use crate::records::topology::extrude_selection::DesignOperandRole;
use cadmpeg_core::container::ContainerRole;
use cadmpeg_core::decode::u64_from_index;
use cadmpeg_core::CodecError;
use std::collections::{HashMap, HashSet};

/// Native records a Pipe binding joins.
pub(crate) struct PipeSources<'a> {
    pub(crate) types: &'a [SegmentType],
    pub(crate) headers: &'a [DesignRecordHeader],
    pub(crate) owners: &'a [DesignParameterOwner],
    pub(crate) groups: &'a [DesignConstructionOperandGroup],
}

/// What reads of one Pipe scope.
#[derive(Debug)]
struct PipeReading {
    prefix: Option<PipePrefix>,
    /// Marked references between the prefix and the reference table, with the
    /// offsets of their targets.
    prefix_references: Vec<(u32, u64)>,
    points: Vec<DesignWorkPointConstruction>,
    section: Option<DesignPipeSection>,
    /// The construction of a scope that holds every rule of the source framing
    /// and of the native relation.
    construction: Option<DesignPipeConstruction>,
}

/// Walk one Pipe scope and its records. A record that fails a rule leaves the
/// scope without a construction and the other parts in the reading.
fn read_scope(
    bytes: &[u8],
    scope: &DesignParameterScope,
    frames: &HashMap<u64, Option<&DesignPrimaryFrame<'_>>>,
    records: &IndexedRecordOffsets,
    index: &PipeIndex<'_>,
) -> Option<PipeReading> {
    let frame = |id: u32| frames.get(&u64::from(id)).copied().flatten();
    let own = frame(scope.record_index)?;
    if !pipe::is_pipe(own.design_type)
        || u64_from_index(own.start) != scope.byte_offset()
        || u64_from_index(own.member_end) != scope.paired_byte_offset()
    {
        return None;
    }
    let table = usize::try_from(scope.reference_count_offset()).ok()?;
    if table < own.start || table > own.member_end {
        return None;
    }
    let segment = design_segment(&scope.id)?;
    let mut exact = own.class_tag == scope.class_tag;

    let mut lanes = Vec::new();
    let mut point_records = Vec::new();
    let mut points = Vec::new();
    let mut settings = Vec::new();
    let members = scope.reference_members();
    for id in members.values().copied() {
        let Some(selected) = frame(id) else {
            exact = false;
            continue;
        };
        if pipe::is_scalar(selected.design_type) {
            if let Some((ordinal, owner)) = scalar_owner(
                bytes,
                scope,
                selected,
                records,
                index.owner(segment, id),
                id,
            ) {
                exact &= owner.class_tag() == &selected.class_tag;
                lanes.push((ordinal, id));
            } else {
                exact = false;
            }
        } else if pipe::is_settings(selected.design_type) {
            settings.push(id);
        } else if pipe::is_point(selected.design_type) {
            point_records.push(id);
            if let Some(point) = point_data(bytes, records, selected, id) {
                points.push(point);
            } else {
                exact = false;
            }
        }
    }
    exact &= point_records.len() <= 1 && lanes.iter().map(|(ordinal, _)| *ordinal).eq(0..4);
    lanes.sort_unstable();
    let lanes = match lanes[..] {
        [(0, forward), (1, reverse), (2, size), (3, thickness)] => {
            Some([forward, reverse, size, thickness])
        }
        _ => None,
    };

    let mut claimed = lanes
        .iter()
        .flatten()
        .chain(&settings)
        .copied()
        .collect::<HashSet<_>>();
    let mut paths = Vec::new();
    for group in index.groups(segment, scope.record_index) {
        exact &= frame(group.record_index).is_some_and(|selected| {
            u64_from_index(selected.start) == group.byte_offset
                && u64_from_index(selected.member_end) == group.paired_byte_offset
                && selected.class_tag == group.class_tag
        });
        claimed.insert(group.record_index);
        claimed.extend(group.members().iter().map(|member| member.value));
        if group.role() == DesignOperandRole::ROLE_0X5 {
            paths.push(group.record_index);
        }
    }

    let prefix = pipe_prefix(bytes.get(..table)?, own.start);
    let after_prefix = prefix.as_ref().and_then(|prefix| {
        usize::try_from(prefix.opaque_post_operation_offset)
            .ok()?
            .checked_add(2)
    });
    let prefix_references = after_prefix
        .into_iter()
        .flat_map(|after_prefix| after_prefix..table)
        .filter(|at| at.checked_add(11).is_some_and(|end| end <= table))
        .filter_map(|at| Some((marked_record_reference(bytes, at)?, u64_from_index(at + 1))))
        .collect::<Vec<_>>();

    let actual = members.values().copied().collect::<HashSet<_>>();
    let section = match (after_prefix, lanes, &settings[..], &paths[..]) {
        (Some(after_prefix), Some(lanes), [settings], [path])
            if point_records.is_empty() && actual.len() == members.len() && actual == claimed =>
        {
            section_frame_shape(bytes, table, after_prefix, lanes, *settings, *path)
        }
        _ => None,
    };

    let mut reading = PipeReading {
        prefix,
        prefix_references,
        points,
        section,
        construction: None,
    };
    if let Some(lanes) = lanes.filter(|_| exact) {
        reading.construction = construction(&reading, lanes)
            .filter(|construction| index.check_relation(scope, construction).is_some());
    }
    Some(reading)
}

/// The construction that a reading with every record in place states.
fn construction(reading: &PipeReading, record_indexes: [u32; 4]) -> Option<DesignPipeConstruction> {
    let mut construction = reading.prefix.as_ref()?.construction()?;
    construction.record_indexes = record_indexes;
    construction.section = reading.section;
    if let Some(point_data) = reading.points.first() {
        // Exactly one marked reference between the prefix and the reference
        // table names the point-data record.
        let mut named = reading
            .prefix_references
            .iter()
            .filter(|(id, _)| *id == point_data.point_record_index);
        let (_, prefix_reference_offset) = *named.next()?;
        if named.next().is_some() {
            return None;
        }
        construction.point_selection = Some(DesignPipePointSelection {
            prefix_reference_offset,
            point_data: point_data.clone(),
        });
    }
    Some(construction)
}

/// The ordinal of scalar record `id` and the parameter owner that states the
/// same value in the same frame.
fn scalar_owner<'a>(
    bytes: &[u8],
    scope: &DesignParameterScope,
    selected: &DesignPrimaryFrame<'_>,
    records: &IndexedRecordOffsets,
    owner: Option<&'a DesignParameterOwner>,
    id: u32,
) -> Option<(u8, &'a DesignParameterOwner)> {
    let scalar = exact_fixed_scalar(bytes, records, id)?;
    let owner = owner?;
    (scalar.ordinal < 4
        && scalar.owner_record_index == Some(scope.record_index)
        && scalar.start == u64_from_index(selected.start)
        && scalar.end == u64_from_index(selected.member_end)
        && scalar.value.get().to_bits() == owner.evaluated_value().get().to_bits()
        && scalar.value_offset == owner.evaluated_value_offset()
        && owner.byte_offset() == scalar.start
        && owner.byte_offset().checked_add(owner.frame_length()) == Some(scalar.end)
        && owner.local_ordinal() == u32::from(scalar.ordinal)
        && owner.scope_record_index() == scope.record_index)
        .then_some((scalar.ordinal, owner))
}

/// The point data that record `id` stores in its primary frame.
fn point_data(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    selected: &DesignPrimaryFrame<'_>,
    id: u32,
) -> Option<DesignWorkPointConstruction> {
    let types = crate::design::decode::meta::StreamTypes::from_iter([(
        u64::from(id),
        (
            selected.design_type.type_guid.as_str(),
            selected.design_type.version,
        ),
    )]);
    exact_point_data_construction(bytes, records, std::iter::once(&id), &types).filter(|point| {
        point.point_record_byte_offset == u64_from_index(selected.start)
            && records
                .frames(id)
                .any(|(start, end)| start == selected.start && end == selected.member_end)
    })
}

/// Bind every Pipe scope whose source framing and complete native relation
/// are exact. Other Pipe scopes keep no construction.
pub(crate) fn bind_constructions(
    scan: &ContainerScan,
    sources: &PipeSources<'_>,
    scopes: &mut [DesignParameterScope],
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Result<(), CodecError> {
    if !scopes
        .iter()
        .any(|scope| scope.kind() == DesignFeatureKind::Pipe)
    {
        return Ok(());
    }
    let index = PipeIndex::new(
        sources.types,
        sources.headers,
        sources.owners,
        sources.groups,
    );
    let mut bindings = Vec::new();
    for entry in scan
        .entries
        .iter()
        .filter(|entry| scan.is_design_stream(entry, ContainerRole::Bulkstream))
    {
        let stream = crate::ids::native_scope(&entry.name);
        let Some(meta) = metadata_for_bulk_stream(scan, &entry.name)? else {
            continue;
        };
        let bytes = scan.entry_bytes(&entry.name)?;
        let Ok(frames) = scan_design_primary_frames(scan, &entry.name, &meta) else {
            continue;
        };
        // A record repeated in the primary index has no unique frame.
        let mut indexed = HashMap::new();
        for frame in &frames {
            indexed
                .entry(frame.entity_id)
                .and_modify(|slot| *slot = None)
                .or_insert(Some(frame));
        }
        let records = scan.design_record_offsets(&entry.name)?;
        for (ordinal, scope) in scopes.iter().enumerate().filter(|(_, scope)| {
            scope.kind() == DesignFeatureKind::Pipe
                && crate::ids::native_stream(&scope.id) == Some(stream.as_str())
        }) {
            let Some(reading) = read_scope(bytes, scope, &indexed, &records, &index) else {
                continue;
            };
            if let Some(construction) = reading.construction {
                bindings.push((ordinal, construction));
            } else {
                let mut omitted = Vec::new();
                if let Some(prefix) = reading.prefix {
                    if prefix.operation_value.is_some() {
                        omitted.push("the operation control");
                    }
                    if prefix.is_hollow_value.is_some() {
                        omitted.push("the hollow control");
                    }
                    if prefix.opaque_post_operation.is_some() {
                        omitted.push("the opaque prefix bytes");
                    }
                }
                if !reading.prefix_references.is_empty() {
                    omitted.push("the prefix references");
                }
                if !reading.points.is_empty() {
                    omitted.push("the point constructions");
                }
                if reading.section.is_some() {
                    omitted.push("the section frame");
                }
                if !omitted.is_empty() {
                    losses.push(crate::loss::F3dLossCode::FeatureNativeValueOmitted.note(format!(
                        "scope {}: the incomplete Pipe has {} that the design and native records do not state.",
                        scope.id, omitted.join(", "),
                    )));
                }
            }
        }
    }
    for (ordinal, construction) in bindings {
        if let DesignScopePayloadMut::Pipe(slot) = scopes[ordinal].payload_mut() {
            *slot = Some(construction);
        }
    }
    Ok(())
}

#[derive(Debug, Clone)]
pub(crate) struct PipePrefix {
    pub(crate) operation: Option<crate::records::feature::extrude::DesignExtrudeOperation>,
    pub(crate) operation_value: Option<u32>,
    pub(crate) operation_offset: u64,
    pub(crate) is_hollow_value: Option<u8>,
    pub(crate) is_hollow_offset: u64,
    pub(crate) opaque_post_operation: Option<cadmpeg_ir::native::bytes::NativeBytes<[u8; 2]>>,
    pub(crate) opaque_post_operation_offset: u64,
}

pub(crate) fn pipe_prefix(bytes: &[u8], start: usize) -> Option<PipePrefix> {
    let frame = bytes.get(start..)?;
    let (hollow_at, operation_at, opaque_at) =
        if frame.get(compact::ZERO_RUN_10..compact::IS_HOLLOW) == Some(&[0; 10]) {
            (
                compact::IS_HOLLOW,
                compact::OPERATION,
                compact::OPAQUE_POST_OPERATION,
            )
        } else if frame.get(legacy::ZERO_RUN_9..legacy::PREFIX_MARKER) == Some(&[0; 9])
            && frame.get(legacy::PREFIX_MARKER) == Some(&legacy::PREFIX_MARKER_VALUE)
            && frame.get(legacy::ZERO_RUN_4..legacy::IS_HOLLOW) == Some(&[0; 4])
        {
            (
                legacy::IS_HOLLOW,
                legacy::OPERATION,
                legacy::OPAQUE_POST_OPERATION,
            )
        } else {
            return None;
        };
    let at = |offset: usize| u64::try_from(start.checked_add(offset)?).ok();
    let opaque: Option<[u8; 2]> = frame
        .get(opaque_at..opaque_at.checked_add(2)?)
        .and_then(|bytes| bytes.try_into().ok());
    Some(PipePrefix {
        operation: extrude_operation_at(frame, operation_at),
        operation_value: cadmpeg_core::decode::View::u32_le_at(frame, operation_at),
        operation_offset: at(operation_at)?,
        is_hollow_value: frame.get(hollow_at).copied(),
        is_hollow_offset: at(hollow_at)?,
        opaque_post_operation: opaque.map(cadmpeg_ir::native::bytes::NativeBytes::new),
        opaque_post_operation_offset: at(opaque_at)?,
    })
}

impl PipePrefix {
    /// The construction of a prefix whose controls all have a known value,
    /// without the records that the scope references.
    fn construction(&self) -> Option<DesignPipeConstruction> {
        let is_hollow = match self.is_hollow_value? {
            0 => false,
            1 => true,
            _ => return None,
        };
        Some(DesignPipeConstruction {
            operation: self.operation?,
            operation_offset: self.operation_offset,
            is_hollow,
            is_hollow_offset: self.is_hollow_offset,
            opaque_post_operation: self.opaque_post_operation?,
            opaque_post_operation_offset: self.opaque_post_operation_offset,
            record_indexes: [0; 4],
            point_selection: None,
            section: None,
        })
    }
}

/// Read the section shape when the section frame after the prefix names
/// exactly the scalar owners and settings record, then the path group.
fn section_frame_shape(
    bytes: &[u8],
    table: usize,
    start: usize,
    owners: [u32; 4],
    settings: u32,
    path: u32,
) -> Option<DesignPipeSection> {
    let frame = bytes.get(start..table)?;
    let typed = typed_local_reference_target(frame, 0).is_some();
    let growth = if typed { TYPED_REFERENCE_GROWTH } else { 0 };
    let shape = DesignPipeSection::shape_delta(typed);
    if frame.len() < shape.checked_add(4)? {
        return None;
    }
    let mut named = (0..5)
        .map(|ordinal| {
            local_reference_target(frame, ordinal * (MARKED_REFERENCE_LEN + growth), typed)
        })
        .collect::<Option<Vec<_>>>()?;
    named.sort_unstable();
    let mut expected = owners.to_vec();
    expected.push(settings);
    expected.sort_unstable();
    if named != expected
        || frame.get(section_frame::ZERO_BYTE + 5 * growth) != Some(&section_frame::ZERO_BYTE_VALUE)
        || local_reference_target(
            frame,
            section_frame::PATH_GROUP_REFERENCE + 5 * growth,
            typed,
        ) != Some(path)
    {
        return None;
    }
    Some(DesignPipeSection {
        shape_value: cadmpeg_core::decode::View::u32_le_at(frame, shape)?,
        shape_offset: u64_from_index(start.checked_add(shape)?),
    })
}

#[cfg(test)]
mod tests;
