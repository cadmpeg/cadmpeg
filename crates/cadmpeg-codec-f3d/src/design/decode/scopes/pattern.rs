// SPDX-License-Identifier: Apache-2.0
//! Exact rectangular and circular pattern constructions and their axes.

use cadmpeg_core::convert::{f64_from_index, truncate_f64_to_u32};
use cadmpeg_core::decode::u64_from_index;

use super::shared_frames::exact_fixed_scalar;
use super::shared_frames::marked_record_reference;
use super::shared_frames::rigid_transform_at;
use crate::bytes::finite_reals_at;
use crate::bytes::lp_ascii_filtered_view;
use crate::design::decode::operands::entity_selections::{
    parse_compact_three_record_entity_selection_frame, parse_entity_selection_frame,
};
use crate::design::decode::operands::work_constructions::TRACKED_ENTITY_IDENTITY_TYPE_GUID;
use crate::design::decode::text::relaxed_guid_end;
use crate::design::design_feature_family;
use crate::design::DesignFeatureFamily;
use crate::ids::native_stream;
use crate::metastream::next_indexed_record_offset;
use crate::metastream::IndexedRecordOffsets;
use crate::records::feature::patterns;
use crate::records::feature::patterns::DesignCircularPatternConstruction;
use crate::records::feature::patterns::DesignRectangularPatternConstruction;
use crate::records::feature::patterns::DesignRectangularPatternInstances;
use crate::records::feature::patterns::RectangularPatternSearchCap;
use crate::records::feature::scope::DesignParameterScope;
use crate::records::identity::Located;
use crate::records::parameters::DesignParameterOwner;
use cadmpeg_core::decode::{bounded_len, View, WorkBudget};
use cadmpeg_core::CodecError;
use cadmpeg_ir::scalar::FiniteReal;

const EPS_SCOPES_EXACT_RECTANGULAR_PATTERN_INSTANCES_E8: f64 = 1.0e-8;

const EPS_SCOPES_SAME_TRANSFORM_BASIS_E10: f64 = 1.0e-10;

const DIRECTION_SELECTION_TYPE_GUID: &str = "5A1BF548-241F-46FD-9FB5-E4B05126EB9D";

pub(super) fn exact_rectangular_pattern_construction(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    scope: &DesignParameterScope,
    parameter_owners: &[DesignParameterOwner],
    stream_types: &crate::design::decode::meta::StreamTypes<'_>,
) -> Result<Option<DesignRectangularPatternConstruction>, CodecError> {
    let parsed = (|| {
        if design_feature_family(&scope.kind()) != Some(DesignFeatureFamily::RectangularPattern) {
            return None;
        }
        let stream = native_stream(&scope.id)?;
        let mut lanes = parameter_owners.iter().filter(|owner| {
            native_stream(owner.id()) == Some(stream)
                && owner.scope_record_index() == scope.record_index
        });
        let mut ordered_lanes = [lanes.next()?, lanes.next()?, lanes.next()?, lanes.next()?];
        if lanes.next().is_some() {
            return None;
        }
        ordered_lanes.sort_by_key(|left| left.local_ordinal());
        let [u_count, v_count, u_extent, v_extent] = ordered_lanes;
        if [u_count, v_count, u_extent, v_extent]
            .iter()
            .enumerate()
            .any(|(ordinal, owner)| u32::try_from(ordinal) != Ok(owner.local_ordinal()))
        {
            return None;
        }
        let exact_count = |value: f64| {
            (value > 0.0 && value <= f64::from(u32::MAX) && value.fract() == 0.0)
                .then(|| truncate_f64_to_u32(value))
                .flatten()
        };
        let u_count_value = exact_count(u_count.evaluated_value().get())?;
        let v_count_value = exact_count(v_count.evaluated_value().get())?;
        let construction = DesignRectangularPatternConstruction::try_from(
            patterns::DesignRectangularPatternConstructionWire {
                u_count: u_count_value,
                v_count: v_count_value,
                u_extent: u_extent.evaluated_value().get(),
                v_extent: v_extent.evaluated_value().get(),
                owner_record_indices: [
                    u_count.record_index(),
                    v_count.record_index(),
                    u_extent.record_index(),
                    v_extent.record_index(),
                ],
                value_offsets: [
                    u_count.evaluated_value_offset(),
                    v_count.evaluated_value_offset(),
                    u_extent.evaluated_value_offset(),
                    v_extent.evaluated_value_offset(),
                ],
                instances: None,
                instance_search_cap: None,
                directions: Vec::new(),
                secondary_direction: None,
                distribution: None,
            },
        )
        .ok()?;
        Some(construction)
    })();
    let Some(mut construction) = parsed else {
        return Ok(None);
    };
    let stored_directions =
        exact_rectangular_pattern_directions(bytes, records, scope, stream_types);
    let directions = active_direction_records(&construction, stored_directions.clone());
    let secondary = exact_rectangular_pattern_secondary_direction(
        bytes,
        records,
        scope,
        &construction,
        &directions,
    );
    construction
        .try_set_secondary_direction(secondary)
        .map_err(CodecError::malformed)?;
    construction.set_distribution(exact_rectangular_pattern_distribution(
        bytes,
        records,
        scope,
        &construction,
        &stored_directions,
        stream_types,
    ));
    if directions.len() == construction.bound_direction_record_count() {
        construction
            .try_set_directions(directions)
            .map_err(CodecError::malformed)?;
    }
    let spaced = construction
        .distribution()
        .is_some_and(|distribution| !distribution.total_extent.value);
    if !spaced {
        match exact_rectangular_pattern_instances(
            bytes,
            records,
            scope,
            &construction,
            RectangularPatternSearchCap::limit,
        ) {
            InstanceSearch::Resolved(instances) => construction
                .try_set_instances(Some(*instances))
                .map_err(CodecError::malformed)?,
            InstanceSearch::Unresolved => {}
            InstanceSearch::Capped(cap) => construction
                .mark_instance_search_capped(cap)
                .map_err(CodecError::malformed)?,
        }
    }
    Ok(Some(construction))
}

pub(super) fn linked_direction_losses(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    scope: &str,
    directions: &[patterns::DesignRectangularPatternDirection],
) -> Vec<cadmpeg_ir::report::loss::LossNote> {
    use crate::layout::rectangular_pattern_direction_record as frame;
    use crate::layout::rectangular_pattern_linked_extent_direction_record as linked_extent;
    use crate::layout::rectangular_pattern_linked_spacing_direction_record as linked;
    directions.iter().filter_map(|direction| {
        let (start, _) = records.frames(direction.record_index).find(|(start, end)| {
            matches!(end.checked_sub(*start), Some(length) if length == linked::LEN || length == linked_extent::LEN)
                && u64::try_from(start + frame::ORIGIN).ok() == Some(direction.origin_offset)
        })?;
        let one = marked_record_reference(bytes, start + linked::SELECTION_LINK_ONE)?;
        let two = marked_record_reference(bytes, start + linked::SELECTION_LINK_TWO)?;
        Some(crate::loss::F3dLossCode::FeatureRectangularPatternDirectionLinksNative.note(format!(
            "scope {scope} retains auxiliary selection links {one} and {two} of direction record {} in its native bytes.", direction.record_index
        )))
    }).collect()
}

/// The assumption that the only direction record of `scope` belongs to
/// direction two, when only direction two is active and no pattern payload
/// assigns the record.
pub(super) fn lone_direction_two_record_loss(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    scope: &DesignParameterScope,
    construction: &DesignRectangularPatternConstruction,
    stream_types: &crate::design::decode::meta::StreamTypes<'_>,
) -> Option<cadmpeg_ir::report::loss::LossNote> {
    let [record] = construction.directions() else {
        return None;
    };
    // At count one, a block without a payload V direction reads only when it
    // names the record as the record of direction two.
    let assigned = construction.secondary_direction().is_some()
        || (construction.u_count() == 1 && construction.distribution().is_some());
    if construction.active_directions() != [false, true]
        || assigned
        || exact_rectangular_pattern_directions(bytes, records, scope, stream_types).len() != 1
    {
        return None;
    }
    Some(
        crate::loss::F3dLossCode::FeatureRectangularPatternDirectionTwoRecordAssumed.note(format!(
            "scope {} stores one direction record {} that no pattern payload assigns, and it is read as the record of active direction two",
            scope.id, record.record_index
        )),
    )
}

/// The direction records of the active directions. A scope that stores both
/// direction slots, direction one first, keeps the record of an inactive
/// direction; every other record list is returned whole.
fn active_direction_records(
    construction: &DesignRectangularPatternConstruction,
    directions: Vec<patterns::DesignRectangularPatternDirection>,
) -> Vec<patterns::DesignRectangularPatternDirection> {
    if directions.len() != 2 {
        return directions;
    }
    directions
        .into_iter()
        .zip(construction.active_directions())
        .filter_map(|(direction, active)| active.then_some(direction))
        .collect()
}

/// The direction records of a rectangular-pattern scope, in reference order.
fn exact_rectangular_pattern_directions(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    scope: &DesignParameterScope,
    stream_types: &crate::design::decode::meta::StreamTypes<'_>,
) -> Vec<patterns::DesignRectangularPatternDirection> {
    let mut directions = Vec::new();
    for (record_index, selection_record_index) in scope
        .reference_members()
        .values()
        .zip(scope.reference_members().values().skip(1))
    {
        for (start, paired_at) in records.frames(*record_index) {
            if let Some(direction) = exact_rectangular_pattern_direction(
                bytes,
                start,
                paired_at,
                *record_index,
                *selection_record_index,
                scope.record_index,
            ) {
                directions.push(patterns::DesignRectangularPatternDirection {
                    selection_identity: selection_identity(
                        bytes,
                        records,
                        stream_types,
                        *selection_record_index,
                    ),
                    ..direction
                });
            }
        }
    }
    directions
}

/// The compact identity of the persistent entity selection at `record`, the
/// selection operand of a direction record.
fn selection_identity(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    stream_types: &crate::design::decode::meta::StreamTypes<'_>,
    record: u32,
) -> Option<Located<u64>> {
    if stream_types.get(u64::from(record)) != Some((DIRECTION_SELECTION_TYPE_GUID, 1))
        || stream_types.get(u64::from(record.checked_add(3)?))
            != Some((TRACKED_ENTITY_IDENTITY_TYPE_GUID, 0))
    {
        return None;
    }
    let start = *records.offsets(record).first()?;
    let (class_tag, _) = lp_ascii_filtered_view(bytes, start, 3..=3, u8::is_ascii_digit)?;
    let frame = parse_entity_selection_frame(bytes, record, u64::try_from(start).ok()?, class_tag)?;
    frame.secondary.is_none().then_some(Located {
        value: frame.primary_identity,
        offset: frame.primary_identity_offset,
    })
}

fn exact_rectangular_pattern_direction(
    bytes: &[u8],
    start: usize,
    paired_at: usize,
    record_index: u32,
    selection_record_index: u32,
    scope_record_index: u32,
) -> Option<patterns::DesignRectangularPatternDirection> {
    exact_pattern_direction_frame(
        bytes,
        start,
        paired_at,
        record_index,
        selection_record_index,
        scope_record_index,
        false,
    )
}

/// Length of a plain local reference with its zero tail.
const PLAIN_REFERENCE_LEN: usize = 11;

fn exact_pattern_direction_frame(
    bytes: &[u8],
    start: usize,
    paired_at: usize,
    record_index: u32,
    selection_record_index: u32,
    scope_record_index: u32,
    circular_axis: bool,
) -> Option<patterns::DesignRectangularPatternDirection> {
    use crate::layout::circular_pattern_axis_record as circular;
    use crate::layout::circular_pattern_linked_axis_record as linked_circular;
    use crate::layout::rectangular_pattern_compact_extent_direction_record as compact_extent;
    use crate::layout::rectangular_pattern_compact_spacing_direction_record as compact;
    use crate::layout::rectangular_pattern_direction_record as frame;
    use crate::layout::rectangular_pattern_linked_extent_direction_record as linked_extent;
    use crate::layout::rectangular_pattern_linked_spacing_direction_record as linked;
    use crate::layout::rectangular_pattern_spacing_direction_record as spacing;
    use crate::layout::rectangular_pattern_typed_compact_spacing_direction_record as typed_compact;

    let entity_kind = View::u32_le_at(bytes, start + frame::ENTITY_KIND)?;
    let length = paired_at.checked_sub(start)?;
    let typed = length == typed_compact::LEN;
    let length = if typed { compact::LEN } else { length };
    let shift = match (length, entity_kind) {
        (frame::LEN, 8) => 0,
        (circular::LEN, circular::CONTROL_VALUE) if circular_axis => 0,
        (linked_circular::LEN, circular::CONTROL_VALUE)
            if circular_axis && bytes.get(start + spacing::SPACING_FLAG) == Some(&0) =>
        {
            1
        }
        (spacing::LEN, 7 | 8 | 10) if bytes.get(start + spacing::SPACING_FLAG) == Some(&0) => 1,
        (
            spacing::LEN,
            patterns::AXIS_OF_FACE
            | patterns::AXIS_OF_CIRCULAR_EDGE
            | patterns::AXIS_OF_CIRCULAR_SKETCH_CURVE,
        ) if circular_axis && bytes.get(start + spacing::SPACING_FLAG) == Some(&0) => 1,
        (compact::LEN, 7 | 8)
        | (compact_extent::LEN, 8 | 10)
        | (linked::LEN, 7)
        | (linked_extent::LEN, 8) => 0,
        _ => return None,
    };
    let circular_links = circular_axis && length == linked_circular::LEN;
    let compact_spacing = length == compact::LEN;
    let linked_unflagged = length == linked_extent::LEN;
    let linked_record = length == linked::LEN || linked_unflagged;
    let extent_form = length == compact_extent::LEN || linked_record;
    // The typed spelling widens each reference before a field.
    let widened = |plain: usize| {
        let references = [
            compact::SELECTION_REFERENCE,
            compact::AUXILIARY_REFERENCE,
            compact::INDEX_PLUS_TWO_REFERENCE,
            compact::INDEX_PLUS_ONE_REFERENCE,
            compact::SCOPE_REFERENCE,
        ];
        let before = references.iter().filter(|at| **at < plain).count();
        let widening = crate::bytes::TYPED_LOCAL_REFERENCE_LEN - PLAIN_REFERENCE_LEN;
        start + plain + if typed { before * widening } else { 0 }
    };
    let reference = |at| crate::bytes::local_reference_target(bytes, at, typed);
    let at = |offset| {
        widened(if circular_links && offset >= frame::AUXILIARY_COUNT {
            offset + (linked_circular::AUXILIARY_COUNT - frame::AUXILIARY_COUNT)
        } else if circular_links && offset >= frame::NEGATIVE_ONES {
            offset + (linked_circular::NEGATIVE_ONES - frame::NEGATIVE_ONES)
        } else if linked_unflagged && offset >= frame::INDEX_PLUS_ONE_REFERENCE {
            offset - (frame::INDEX_PLUS_ONE_REFERENCE - linked_extent::INDEX_PLUS_ONE_REFERENCE)
        } else if linked_record && offset >= frame::AUXILIARY_COUNT {
            offset - (frame::AUXILIARY_COUNT - linked::AUXILIARY_COUNT)
        } else if extent_form && offset >= frame::SELECTION_COUNT {
            offset - (frame::SELECTION_COUNT - compact_extent::SELECTION_COUNT)
        } else if compact_spacing && offset >= frame::INDEX_PLUS_ONE_REFERENCE {
            offset - (frame::INDEX_PLUS_ONE_REFERENCE - compact::INDEX_PLUS_ONE_REFERENCE)
        } else if compact_spacing && offset >= frame::SELECTION_COUNT {
            offset - (frame::SELECTION_COUNT - compact::SELECTION_COUNT)
        } else {
            offset + shift
        })
    };
    let header = start + frame::INDEXED_HEADER;
    let (class_tag, after_tag) =
        lp_ascii_filtered_view(bytes, header, 0..=2000, u8::is_ascii_graphic)?;
    let selection_kind = View::u32_le_at(bytes, start + frame::SELECTION_KIND)?;
    if class_tag.len() != 3
        || !class_tag.bytes().all(|byte| byte.is_ascii_digit())
        || after_tag != header + 7
        || View::u32_le_at(bytes, after_tag) != Some(record_index)
        || bytes.get(start + frame::ZERO_RUN_10..start + frame::SELECTION_KIND) != Some(&[0; 10])
        || !matches!(selection_kind, 8 | 16)
        || bytes.get(start + frame::ZERO_RUN_16..start + frame::ENTITY_KIND) != Some(&[0; 16])
        || (!compact_spacing
            && !extent_form
            && (0..3).any(|lane| {
                View::f64_le_at(bytes, at(frame::NEGATIVE_ONES) + lane * 8) != Some(-1.0)
            }))
        || View::u32_le_at(bytes, at(frame::SELECTION_COUNT)) != Some(1)
        || reference(at(frame::SELECTION_REFERENCE)) != Some(selection_record_index)
        || if linked_record || circular_links {
            if circular_links {
                [
                    linked_circular::SELECTION_LINK_ONE,
                    linked_circular::SELECTION_LINK_TWO,
                ]
            } else {
                [linked::SELECTION_LINK_ONE, linked::SELECTION_LINK_TWO]
            }
            .into_iter()
            .any(|offset| marked_record_reference(bytes, start + offset).is_none())
        } else {
            bytes.get(at(frame::ZERO_RUN_2)..at(frame::AUXILIARY_COUNT)) != Some(&[0; 2])
        }
        || View::u32_le_at(bytes, at(frame::AUXILIARY_COUNT)) != Some(1)
        || reference(at(frame::AUXILIARY_REFERENCE)).is_none()
        || View::u64_le_at(bytes, at(frame::ROLE)) != Some(0x0000_0004_0000_0000)
        || bytes.get(at(frame::ZERO_RUN_AFTER_ROLE)..at(frame::OPAQUE_INDEX)) != Some(&[0; 10])
    {
        return None;
    }
    let opaque_index = View::u32_le_at(bytes, at(frame::OPAQUE_INDEX))?;
    if opaque_index == 0
        || !View::f64_le_at(bytes, at(frame::OPAQUE_SCALAR))?.is_finite()
        || View::u32_le_at(bytes, at(frame::OPAQUE_INDEX_REPEAT)) != Some(opaque_index)
        || reference(at(frame::INDEX_PLUS_TWO_REFERENCE)) != record_index.checked_add(2)
        || (!(compact_spacing || linked_unflagged)
            && bytes.get(at(frame::SEPARATOR_FLAG)) != Some(&1))
        || bytes.get(
            if compact_spacing {
                widened(compact::SEPARATOR_ZERO_RUN)
            } else if linked_unflagged {
                start + linked_extent::SEPARATOR_ZERO_RUN
            } else {
                at(frame::SEPARATOR_ZERO_RUN)
            }..at(frame::INDEX_PLUS_ONE_REFERENCE),
        ) != Some(&[0; 2])
        || reference(at(frame::INDEX_PLUS_ONE_REFERENCE)) != record_index.checked_add(1)
        || bytes.get(at(frame::SCOPE_SEPARATOR)) != Some(&0)
        || reference(at(frame::SCOPE_REFERENCE)) != Some(scope_record_index)
    {
        return None;
    }
    let (paired_class_tag, paired_after_tag) =
        lp_ascii_filtered_view(bytes, paired_at, 0..=2000, u8::is_ascii_graphic)?;
    if paired_class_tag.len() != 3
        || !paired_class_tag.bytes().all(|byte| byte.is_ascii_digit())
        || paired_after_tag != paired_at + 7
        || View::u32_le_at(bytes, paired_after_tag) != Some(record_index)
    {
        return None;
    }
    let direction = patterns::DesignRectangularPatternDirection {
        record_index,
        selection_record_index,
        selection_kind,
        entity_kind,
        origin: finite_reals_at(bytes, start + frame::ORIGIN)?,
        origin_offset: u64::try_from(start.checked_add(frame::ORIGIN)?).ok()?,
        displacement: finite_reals_at(bytes, start + frame::DISPLACEMENT)?,
        displacement_offset: u64::try_from(start.checked_add(frame::DISPLACEMENT)?).ok()?,
        selection_identity: None,
    };
    // `direction` admits the entity kinds of a linear direction.
    (circular_axis || direction.direction().is_some()).then_some(direction)
}

/// Spelling of a rectangular-pattern payload.
#[derive(Clone, Copy)]
struct PayloadForm {
    /// The older form, without the sentinels of the prefix and of the
    /// distribution block.
    older: bool,
    /// Each reference is a 51-byte typed local reference.
    typed: bool,
}

impl PayloadForm {
    const ALL: [Self; 3] = [
        Self {
            older: false,
            typed: false,
        },
        Self {
            older: true,
            typed: false,
        },
        Self {
            older: true,
            typed: true,
        },
    ];

    fn reference_len(self) -> usize {
        if self.typed {
            crate::bytes::TYPED_LOCAL_REFERENCE_LEN
        } else {
            PLAIN_REFERENCE_LEN
        }
    }

    fn reference(self, bytes: &[u8], at: usize) -> Option<u32> {
        crate::bytes::local_reference_target(bytes, at, self.typed)
    }

    /// `offset` of the plain spelling, moved by the references before it.
    fn widened(self, offset: usize, references: &[usize]) -> usize {
        let before = references.iter().filter(|at| **at < offset).count();
        offset + before * (self.reference_len() - PLAIN_REFERENCE_LEN)
    }

    /// Offset of a field of the payload prefix.
    fn prefix(self, offset: usize) -> usize {
        use crate::layout::rectangular_pattern_older_payload_prefix as older;
        use crate::layout::rectangular_pattern_payload_prefix as prefix;
        let references = [
            prefix::U_COUNT,
            prefix::V_COUNT,
            prefix::U_DISTANCE,
            prefix::V_DISTANCE,
            prefix::V_COUNT_REPEAT,
            prefix::U_DIRECTION,
        ];
        let shorter = if self.older && offset >= prefix::V_DIRECTION {
            prefix::V_DIRECTION - older::V_DIRECTION
        } else {
            0
        };
        self.widened(offset, &references) - shorter
    }

    /// Offset of a field of the distribution block that follows its body
    /// references.
    fn block(self, offset: usize) -> usize {
        use crate::layout::rectangular_pattern_older_payload_distribution as older;
        use crate::layout::rectangular_pattern_payload_distribution as block;
        if !self.older {
            offset
        } else if offset >= block::DISTANCE_TYPE {
            offset - (block::DISTANCE_TYPE - older::DISTANCE_TYPE)
        } else {
            offset - (block::COMPUTE_OPTION - older::COMPUTE_OPTION)
        }
    }

    /// Offset of a field of the payload suffix.
    fn suffix(self, offset: usize) -> usize {
        use crate::layout::rectangular_pattern_payload_suffix as suffix;
        self.widened(
            offset,
            &[suffix::U_COUNT, suffix::SCOPE, suffix::SEED_GROUP],
        )
    }
}

/// A pattern payload with the offsets of its record, its end, and its suffix.
struct PayloadFrame {
    record_index: u32,
    start: usize,
    end: usize,
    tail: usize,
    form: PayloadForm,
}

/// Whether the payload prefix at `start` in the spelling `form` names the
/// owners of `construction` and the U-direction record.
fn payload_prefix_links(
    bytes: &[u8],
    start: usize,
    form: PayloadForm,
    owners: [u32; 4],
    u_direction: Option<u32>,
) -> bool {
    use crate::layout::rectangular_pattern_payload_prefix as prefix;

    let at = |offset| start + form.prefix(offset);
    let zero = |from: usize, to: usize| {
        bytes
            .get(from..to)
            .is_some_and(|run| run.iter().all(|byte| *byte == 0))
    };
    let tail_holds = if form.older {
        zero(at(prefix::ZERO_TAIL), at(prefix::V_DIRECTION))
    } else {
        zero(at(prefix::ZERO_TAIL), at(prefix::SENTINEL))
            && View::u32_le_at(bytes, at(prefix::SENTINEL)) == Some(u32::MAX)
    };
    tail_holds
        && zero(at(prefix::ZERO_HEAD), at(prefix::FLAG))
        && bytes.get(at(prefix::FLAG)) == Some(&1)
        && View::u32_le_at(bytes, at(prefix::COUNT)) == Some(2)
        && zero(at(prefix::ZERO_MIDDLE), at(prefix::V_COUNT))
        && [prefix::SYMMETRIC, prefix::SYMMETRIC_TWO]
            .into_iter()
            .all(|offset| matches!(bytes.get(at(offset)), Some(0 | 1)))
        && [
            (prefix::U_COUNT, owners[0]),
            (prefix::V_COUNT, owners[1]),
            (prefix::U_DISTANCE, owners[2]),
            (prefix::V_DISTANCE, owners[3]),
            (prefix::V_COUNT_REPEAT, owners[1]),
        ]
        .into_iter()
        .chain(u_direction.map(|index| (prefix::U_DIRECTION, index)))
        .all(|(offset, index)| form.reference(bytes, at(offset)) == Some(index))
}

/// Each pattern payload linked to `scope`, its owners, and the U-direction
/// record, when the scope stores one.
fn rectangular_pattern_payload_frames(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    scope: &DesignParameterScope,
    construction: &DesignRectangularPatternConstruction,
    u_direction: Option<u32>,
) -> Option<Vec<PayloadFrame>> {
    use crate::layout::rectangular_pattern_payload_prefix as prefix;
    use crate::layout::rectangular_pattern_payload_suffix as suffix;

    let owners = construction.owner_record_indices;
    let mut frames = Vec::new();
    for (record_index, offsets) in records.records() {
        for &start in offsets {
            let Some(form) = PayloadForm::ALL
                .into_iter()
                .find(|form| payload_prefix_links(bytes, start, *form, owners, u_direction))
            else {
                continue;
            };
            let block = start + form.prefix(prefix::LEN);
            let end = next_indexed_record_offset(bytes, block)?;
            let Some(length) = end.checked_sub(start) else {
                continue;
            };
            let longest = u64::try_from(length / 4)
                .ok()?
                .min(u64::from(construction.u_count()) * u64::from(construction.v_count()));
            let tails = (0..=longest).filter_map(|suppressed| {
                let suppressed = u32::try_from(suppressed).ok()?;
                let keys = usize::try_from(suppressed).ok()?.checked_mul(4)?;
                let tail = end.checked_sub(form.suffix(suffix::LEN).checked_add(keys)?)?;
                (tail >= block
                    && View::u32_le_at(bytes, tail + form.suffix(suffix::SUPPRESSED_COUNT))
                        == Some(suppressed))
                .then_some(tail)
            });
            for tail in tails {
                let named = |offset| form.reference(bytes, tail + form.suffix(offset));
                let Some(seed_group) = named(suffix::SEED_GROUP) else {
                    continue;
                };
                if named(suffix::U_COUNT) == Some(owners[0])
                    && named(suffix::SCOPE) == Some(scope.record_index)
                    && scope
                        .reference_members()
                        .values()
                        .any(|index| *index == seed_group)
                {
                    frames.push(PayloadFrame {
                        record_index,
                        start,
                        end,
                        tail,
                        form,
                    });
                }
            }
        }
    }
    Some(frames)
}

fn exact_rectangular_pattern_secondary_direction(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    scope: &DesignParameterScope,
    construction: &DesignRectangularPatternConstruction,
    directions: &[patterns::DesignRectangularPatternDirection],
) -> Option<crate::records::identity::Located<[FiniteReal; 3]>> {
    use crate::layout::rectangular_pattern_payload_prefix as prefix;

    let [direction] = directions else {
        return None;
    };
    if !construction.active_directions()[1] {
        return None;
    }
    let mut found = None;
    for PayloadFrame { start, form, .. } in rectangular_pattern_payload_frames(
        bytes,
        records,
        scope,
        construction,
        Some(direction.record_index),
    )? {
        let at = start + form.prefix(prefix::V_DIRECTION);
        let Some(value) = finite_reals_at::<3>(bytes, at) else {
            continue;
        };
        cadmpeg_ir::units::UnitVector3::normalized(cadmpeg_ir::math::Vector3::from(
            value.map(FiniteReal::get),
        ))?;
        let candidate = crate::records::identity::Located {
            value,
            offset: u64::try_from(at).ok()?,
        };
        if found.replace(candidate).is_some() {
            return None;
        }
    }
    found
}

/// Whether `references`, the instance references of the pattern payload
/// `payload`, name one instance record for each grid position except the seed.
fn instance_references_omit_only_the_seed(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    payload: u32,
    references: &[u32],
    counts: [u32; 2],
) -> bool {
    use crate::layout::rectangular_pattern_instance_record as instance;

    let position = |record_index: u32| {
        let &[start] = records.offsets(record_index) else {
            return None;
        };
        let zeros = bytes.get(start + instance::ZERO_RUN..start + instance::KEY)?;
        if zeros.iter().any(|byte| *byte != 0)
            || marked_record_reference(bytes, start + instance::PAYLOAD) != Some(payload)
            || next_indexed_record_offset(bytes, start + instance::ZERO_RUN)
                != Some(start + instance::LEN)
        {
            return None;
        }
        let key = View::u32_le_at(bytes, start + instance::KEY)?;
        patterns::suppressed_instance_position(key)
            .filter(|&[u, v]| [u, v] != [0, 0] && u < counts[0] && v < counts[1])
    };
    let positions = references
        .iter()
        .map(|record_index| position(*record_index))
        .collect::<Option<std::collections::BTreeSet<_>>>();
    let others = u64::from(counts[0]) * u64::from(counts[1]) - 1;
    positions.is_some_and(|positions| {
        others > 0
            && positions.len() == references.len()
            && u64::try_from(positions.len()) == Ok(others)
    })
}

/// The distribution bytes of the one pattern payload linked to `scope`. The
/// block reads only when its entry and instance runs end at the suffix.
fn exact_rectangular_pattern_distribution(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    scope: &DesignParameterScope,
    construction: &DesignRectangularPatternConstruction,
    directions: &[patterns::DesignRectangularPatternDirection],
    stream_types: &crate::design::decode::meta::StreamTypes<'_>,
) -> Option<patterns::DesignRectangularPatternDistribution> {
    use crate::layout::rectangular_pattern_payload_distribution as block;
    use crate::layout::rectangular_pattern_payload_prefix as prefix;
    use crate::layout::rectangular_pattern_payload_suffix as suffix;
    const ENTRY_LEN: usize = 16;
    /// Largest Compute option: `0` Optimized, `1` Identical, `2` Adjust.
    const LAST_COMPUTE_OPTION: u32 = 2;
    /// Bytes a four-byte zero run after one body reference moves the fixed fields back.
    const FOUR_ZERO_SHIFT: usize = 4;

    // With direction one at count one, the block names the direction-two record,
    // or the payload states direction two by its V displacement alone.
    let first = directions.first().map(|direction| direction.record_index);
    let v_direction = first.filter(|_| {
        directions.len() == 1 && construction.u_count() == 1 && construction.v_count() > 1
    });
    let u_direction = first.filter(|_| v_direction.is_none());
    let frames =
        rectangular_pattern_payload_frames(bytes, records, scope, construction, u_direction)?;
    let [PayloadFrame {
        record_index,
        start,
        end,
        tail,
        form,
    }] = frames.as_slice()
    else {
        return None;
    };
    let reference_len = form.reference_len();
    let after_prefix = start + form.prefix(prefix::LEN);
    let head = match bytes.get(after_prefix)? {
        0 if v_direction.is_none() || construction.secondary_direction().is_some() => {
            after_prefix + 1
        }
        1 => {
            let named = form.reference(bytes, after_prefix)?;
            if v_direction.is_some_and(|v_direction| v_direction != named) {
                return None;
            }
            after_prefix + reference_len
        }
        _ => return None,
    };
    let references_at = head + block::ZERO_RUN;
    let bodies = bounded_len(
        u64::from(View::u32_le_at(bytes, head + block::BODY_COUNT)?),
        reference_len,
        end.checked_sub(references_at)?,
    )?;
    let eight_zero_at = head.checked_add(bodies.checked_mul(reference_len)?)?;
    if eight_zero_at.checked_add(form.block(block::LEN))? > *end {
        return None;
    }
    let mut untyped_body_references = 0_u32;
    for body in 0..bodies {
        let target = form.reference(bytes, references_at + body * reference_len)?;
        let is_browser_node = stream_types
            .get(u64::from(target))
            .is_some_and(|(type_guid, _)| {
                type_guid.eq_ignore_ascii_case(crate::records::presentation::BROWSER_NODE_TYPE_GUID)
            });
        if !is_browser_node {
            untyped_body_references = untyped_body_references.checked_add(1)?;
        }
    }
    let zero_runs: &[usize] = if !form.older && head == after_prefix + 1 && bodies == 1 {
        &[0, FOUR_ZERO_SHIFT]
    } else {
        &[0]
    };
    let (at, compute_option) = zero_runs.iter().find_map(|&shift| {
        let at = eight_zero_at.checked_sub(shift)?;
        let compute_option = View::u32_le_at(bytes, at + form.block(block::COMPUTE_OPTION))?;
        (bytes
            .get(at + block::ZERO_RUN + shift..at + form.block(block::COMPUTE_OPTION))?
            .iter()
            .all(|byte| *byte == 0)
            && compute_option <= LAST_COMPUTE_OPTION
            && (form.older || View::u32_le_at(bytes, at + block::SENTINEL) == Some(u32::MAX)))
        .then_some((at, compute_option))
    })?;
    let total_extent = match bytes.get(at + form.block(block::DISTANCE_TYPE))? {
        0 => false,
        1 => true,
        _ => return None,
    };
    let entries =
        usize::try_from(View::u32_le_at(bytes, at + form.block(block::ENTRY_COUNT))?).ok()?;
    let instance_count_at = entries
        .checked_mul(ENTRY_LEN)?
        .checked_add(at + form.block(block::LEN))?;
    let instances = View::u32_le_at(bytes, instance_count_at)?;
    let instances_at = instance_count_at + 4;
    let suffix_at = usize::try_from(instances)
        .ok()?
        .checked_mul(reference_len)?
        .checked_add(instances_at)?;
    if suffix_at != *tail {
        return None;
    }
    let counts = [construction.u_count(), construction.v_count()];
    if u64::from(instances) != u64::from(counts[0]) * u64::from(counts[1]) {
        let references = (instances_at..suffix_at)
            .step_by(reference_len)
            .map(|at| form.reference(bytes, at))
            .collect::<Option<Vec<_>>>()?;
        if !instance_references_omit_only_the_seed(
            bytes,
            records,
            *record_index,
            &references,
            counts,
        ) {
            return None;
        }
    }
    let suppressed_at = tail + form.suffix(suffix::SUPPRESSED_COUNT);
    let keys_at = suppressed_at + 4;
    let suppressed_count = bounded_len(
        u64::from(View::u32_le_at(bytes, suppressed_at)?),
        4,
        end.checked_sub(keys_at)?,
    )?;
    let suppressed = (0..suppressed_count)
        .map(|index| View::u32_le_at(bytes, keys_at + index * 4))
        .collect::<Option<Vec<u32>>>()?;
    let positions = suppressed
        .iter()
        .map(|key| patterns::suppressed_instance_position(*key))
        .collect::<Option<std::collections::BTreeSet<_>>>()?;
    if positions.len() != suppressed.len()
        || positions.iter().any(|&[u, v]| {
            [u, v] == [0, 0] || u >= construction.u_count() || v >= construction.v_count()
        })
    {
        return None;
    }
    // A symmetric byte other than 0 or 1 leaves the distribution unread.
    let flag = |offset: usize| {
        let at = start + form.prefix(offset);
        let value = match bytes.get(at)? {
            0 => false,
            1 => true,
            _ => return None,
        };
        Some(crate::records::identity::Located {
            value,
            offset: u64::try_from(at).ok()?,
        })
    };
    Some(patterns::DesignRectangularPatternDistribution {
        record_index: *record_index,
        symmetric: flag(prefix::SYMMETRIC)?,
        symmetric_two: flag(prefix::SYMMETRIC_TWO)?,
        total_extent: crate::records::identity::Located {
            value: total_extent,
            offset: u64::try_from(at + form.block(block::DISTANCE_TYPE)).ok()?,
        },
        compute_option: crate::records::identity::Located {
            value: compute_option,
            offset: u64::try_from(at + form.block(block::COMPUTE_OPTION)).ok()?,
        },
        seed_kind: crate::records::identity::Located {
            value: View::u32_le_at(bytes, at + form.block(block::SEED_KIND))?,
            offset: u64::try_from(at + form.block(block::SEED_KIND)).ok()?,
        },
        body_references: crate::records::identity::Located {
            value: u32::try_from(bodies).ok()?,
            offset: u64::try_from(head + block::BODY_COUNT).ok()?,
        },
        untyped_body_references,
        suppressed: crate::records::identity::Located {
            value: suppressed,
            offset: u64::try_from(suppressed_at).ok()?,
        },
    })
}

/// Outcome of the rectangular-pattern instance search.
#[derive(Debug, PartialEq)]
enum InstanceSearch {
    /// One exact instance run.
    Resolved(Box<DesignRectangularPatternInstances>),
    /// No unique exact instance run.
    Unresolved,
    /// The search stopped at a local cap.
    Capped(RectangularPatternSearchCap),
}

/// Searches the instance run under the value `limit` gives each local cap.
fn exact_rectangular_pattern_instances(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    scope: &DesignParameterScope,
    construction: &DesignRectangularPatternConstruction,
    limit: fn(RectangularPatternSearchCap) -> usize,
) -> InstanceSearch {
    (|| {
        let (count, extent) = construction.single_run()?;
        let count = usize::try_from(count).ok()?;
        if count > limit(RectangularPatternSearchCap::Instances) {
            return Some(InstanceSearch::Capped(
                RectangularPatternSearchCap::Instances,
            ));
        }
        if scope.reference_members().len() != count.checked_add(6)?
            || !scope
                .reference_members()
                .values()
                .skip(1)
                .take(4)
                .eq(construction.owner_record_indices.iter())
        {
            return None;
        }

        let mut record_indices = Vec::new();
        record_indices.push(*scope.reference_members().values().next()?);
        record_indices.extend(
            scope
                .reference_members()
                .values_in(6..count.checked_add(5)?)?
                .copied(),
        );

        let mut reference_starts = Vec::new();
        for record_index in scope.reference_members().values() {
            reference_starts.push((*record_index, records.first_at_or_after(0, *record_index)?));
        }

        let mut candidates = Vec::new();
        let mut scanned_bytes = 0_usize;
        for record_index in &record_indices {
            let start = reference_starts
                .iter()
                .find_map(|(candidate, offset)| (candidate == record_index).then_some(*offset))?;
            let end = reference_starts
                .iter()
                .filter_map(|(_, offset)| (*offset > start).then_some(*offset))
                .min()?;
            let span = end.checked_sub(start)?;
            if span > limit(RectangularPatternSearchCap::RecordBytes) {
                return Some(InstanceSearch::Capped(
                    RectangularPatternSearchCap::RecordBytes,
                ));
            }
            let Some(total) = scanned_bytes
                .checked_add(span)
                .filter(|total| *total <= limit(RectangularPatternSearchCap::ScannedBytes))
            else {
                return Some(InstanceSearch::Capped(
                    RectangularPatternSearchCap::ScannedBytes,
                ));
            };
            scanned_bytes = total;
            candidates.push(exact_rigid_transform_candidates(bytes, start, end)?);
        }
        let first_candidates = candidates.first()?;
        let final_candidates = candidates.last()?;
        let budget = WorkBudget::new(limit(RectangularPatternSearchCap::RunWork));
        let mut runs = Vec::new();
        for first in first_candidates {
            for final_candidate in final_candidates {
                if !budget.charge() {
                    return Some(InstanceSearch::Capped(RectangularPatternSearchCap::RunWork));
                }
                if !same_transform_basis(&first.0, &final_candidate.0) {
                    continue;
                }
                let delta = translation_delta(&first.0, &final_candidate.0);
                let distance = cadmpeg_ir::math::Vector3::from(delta).norm();
                if (distance - extent.abs()).abs()
                    > EPS_SCOPES_EXACT_RECTANGULAR_PATTERN_INSTANCES_E8
                {
                    continue;
                }

                let mut run = Vec::new();
                run.push(*first);
                let mut unique = true;
                for (ordinal, record_candidates) in candidates[1..count - 1].iter().enumerate() {
                    let fraction = f64_from_index(ordinal + 1)? / f64_from_index(count - 1)?;
                    let mut matched = None;
                    for candidate in record_candidates {
                        if !budget.charge() {
                            return Some(InstanceSearch::Capped(
                                RectangularPatternSearchCap::RunWork,
                            ));
                        }
                        if same_transform_basis(&first.0, &candidate.0)
                            && translation_delta(&first.0, &candidate.0)
                                .iter()
                                .zip(delta)
                                .all(|(value, total)| {
                                    (*value - total * fraction).abs()
                                        <= EPS_SCOPES_EXACT_RECTANGULAR_PATTERN_INSTANCES_E8
                                })
                        {
                            if matched.is_some() {
                                unique = false;
                                break;
                            }
                            matched = Some(candidate);
                        }
                    }
                    let Some(candidate) = matched else {
                        unique = false;
                        break;
                    };
                    if !unique {
                        break;
                    }
                    run.push(*candidate);
                }
                if unique {
                    run.push(*final_candidate);
                    runs.push(run);
                }
            }
        }
        runs.sort_by(|a, b| {
            a.iter()
                .map(|(_, offset)| *offset)
                .cmp(b.iter().map(|(_, offset)| *offset))
        });
        runs.dedup_by(|left, right| left == right);
        let [run] = runs.as_slice() else {
            return None;
        };

        let mut instances = Vec::new();
        for (record_index, (value, offset)) in record_indices.into_iter().zip(run) {
            instances.push(patterns::DesignPatternInstance {
                record_index,
                transform: crate::records::identity::Located {
                    value: *value,
                    offset: *offset,
                },
            });
        }
        Some(InstanceSearch::Resolved(Box::new(
            DesignRectangularPatternInstances::Bodies(instances),
        )))
    })()
    .unwrap_or(InstanceSearch::Unresolved)
}

type TransformCandidate = (crate::records::sketch_placement::SketchPlacementMatrix, u64);

fn exact_rigid_transform_candidates(
    bytes: &[u8],
    start: usize,
    end: usize,
) -> Option<Vec<TransformCandidate>> {
    /// The single byte image of `1.0_f64`, the last lane of a rigid
    /// transform's fixed `0 0 0 1` bottom row.
    const ONE_F64_LE: [u8; 8] = [0, 0, 0, 0, 0, 0, 0xF0, 0x3F];
    let last_exclusive = end.checked_sub(127)?;
    if start >= last_exclusive || end > bytes.len() {
        // An exhaustive scan over this range finds nothing or aborts on its
        // first out-of-bounds sixteen-lane read.
        return None;
    }
    let mut candidates = Vec::new();
    // A valid transform carries exactly `1.0` at lane fifteen and a zero of
    // either sign at lanes twelve to fourteen. Locate the fixed `1.0` image
    // (it cannot overlap itself, so every occurrence surfaces) and read the
    // full sixteen-lane frame only at surviving offsets.
    for hit in memchr::memmem::find_iter(&bytes[start + 120..end], &ONE_F64_LE) {
        let offset = start + hit;
        let zero_lanes_valid = (0..3).all(|lane| {
            let at = offset + 96 + lane * 8;
            bytes[at..at + 7].iter().all(|byte| *byte == 0)
                && (bytes[at + 7] == 0 || bytes[at + 7] == 0x80)
        });
        if !zero_lanes_valid {
            continue;
        }
        if let Some(transform) = rigid_transform_at(bytes, offset) {
            candidates.push((transform, u64::try_from(offset).ok()?));
        }
    }
    (!candidates.is_empty()).then_some(candidates)
}

fn same_transform_basis(
    left: &crate::records::sketch_placement::SketchPlacementMatrix,
    right: &crate::records::sketch_placement::SketchPlacementMatrix,
) -> bool {
    (0..3).all(|row| {
        (0..3).all(|column| {
            (left[row][column] - right[row][column]).abs() <= EPS_SCOPES_SAME_TRANSFORM_BASIS_E10
        })
    })
}

fn translation_delta(
    left: &crate::records::sketch_placement::SketchPlacementMatrix,
    right: &crate::records::sketch_placement::SketchPlacementMatrix,
) -> [f64; 3] {
    [
        right[0][3] - left[0][3],
        right[1][3] - left[1][3],
        right[2][3] - left[2][3],
    ]
}

pub(super) fn exact_circular_pattern_construction_with_owners(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    scope: &DesignParameterScope,
    parameter_owners: &[crate::records::parameters::DesignParameterOwner],
) -> Result<Option<DesignCircularPatternConstruction>, CodecError> {
    let parsed = (|| {
        if design_feature_family(&scope.kind()) != Some(DesignFeatureFamily::CircularPattern) {
            return None;
        }
        let mut solved_candidates = Vec::new();
        let mut extended_candidates = Vec::new();
        let mut unpadded_candidates = Vec::new();
        for (record_index, selection_record_index) in scope
            .reference_members()
            .values()
            .zip(scope.reference_members().values().skip(1))
        {
            for (start, paired_at) in records.frames(*record_index) {
                let arguments = (
                    bytes,
                    start,
                    paired_at,
                    *record_index,
                    *selection_record_index,
                    scope.record_index,
                );
                let (axis, candidates) = if let Some(axis) = exact_circular_pattern_axis(
                    arguments.0,
                    arguments.1,
                    arguments.2,
                    arguments.3,
                    arguments.4,
                    arguments.5,
                ) {
                    (axis, &mut solved_candidates)
                } else if let Some(axis) = exact_extended_circular_pattern_axis(
                    arguments.0,
                    arguments.1,
                    arguments.2,
                    arguments.3,
                    arguments.4,
                    arguments.5,
                ) {
                    let candidates = if paired_at.checked_sub(start)
                        == Some(crate::layout::circular_pattern_axis_record::LEN)
                    {
                        &mut unpadded_candidates
                    } else {
                        &mut extended_candidates
                    };
                    (axis, candidates)
                } else {
                    continue;
                };
                candidates.push(CircularPatternAxisCandidate {
                    axis,
                    axis_record_index: *record_index,
                    selection_record_index: *selection_record_index,
                    separator_flag_offset: None,
                });
            }
        }
        let extended_candidates = inline_axis_candidates(extended_candidates, unpadded_candidates);
        let mut axis_candidates = inline_axis_candidates(solved_candidates, extended_candidates);
        for record_index in scope.reference_members().values() {
            for (start, paired_at) in records.frames(*record_index) {
                let candidate = match exact_legacy_circular_pattern_axis(
                    bytes,
                    records,
                    start,
                    paired_at,
                    *record_index,
                    scope,
                ) {
                    Ok(candidate) => candidate,
                    Err(error) => return Some(Err(error)),
                };
                if let Some((axis, selection_record_index, separator_flag_offset)) = candidate {
                    axis_candidates.push(CircularPatternAxisCandidate {
                        axis,
                        axis_record_index: *record_index,
                        selection_record_index,
                        separator_flag_offset,
                    });
                }
            }
        }
        let axis_index = select_circular_pattern_axis(&axis_candidates)?;
        let CircularPatternAxisCandidate {
            axis,
            axis_record_index,
            selection_record_index,
            separator_flag_offset,
        } = axis_candidates.into_iter().nth(axis_index)?;
        let owner_count_candidates = parameter_owners.iter().filter_map(|owner| {
            if native_stream(owner.id()) != native_stream(&scope.id)
                || owner.scope_record_index() != scope.record_index
                || owner.local_ordinal() != 0
                || owner.evaluated_value().get() <= 0.0
                || owner.evaluated_value().get() > f64::from(u32::MAX)
                || owner.evaluated_value().get().fract() != 0.0
            {
                return None;
            }
            Some((
                truncate_f64_to_u32(owner.evaluated_value().get())?,
                owner.record_index(),
                owner.evaluated_value_offset(),
            ))
        });
        let mut count_candidates = Vec::new();
        for candidate in owner_count_candidates {
            count_candidates.push(candidate);
        }
        if count_candidates.is_empty() {
            for record_index in scope.reference_members().values() {
                if let Some((count, count_offset)) =
                    exact_fixed_pattern_count(bytes, records, *record_index, scope.record_index)
                {
                    count_candidates.push((count, *record_index, count_offset));
                }
            }
        }
        count_candidates.sort_unstable_by(Ord::cmp);
        count_candidates.dedup();
        let [(count, count_record_index, count_offset)] = count_candidates.as_slice() else {
            return None;
        };
        let owner_angle_candidates = parameter_owners.iter().filter_map(|owner| {
            (native_stream(owner.id()) == native_stream(&scope.id)
                && owner.scope_record_index() == scope.record_index
                && owner.local_ordinal() == 1)
                .then_some(())?;
            Some((
                cadmpeg_ir::scalar::NonZeroAngle::new(owner.evaluated_value().get())?,
                owner.record_index(),
                owner.evaluated_value_offset(),
            ))
        });
        let mut angle_candidates = Vec::new();
        for candidate in owner_angle_candidates {
            angle_candidates.push(candidate);
        }
        if angle_candidates.is_empty() {
            for record_index in scope.reference_members().values() {
                let Some(scalar) = exact_fixed_scalar(bytes, records, *record_index) else {
                    continue;
                };
                if scalar.owner_record_index != Some(scope.record_index) || scalar.ordinal != 1 {
                    continue;
                }
                let Some(angle) = cadmpeg_ir::scalar::NonZeroAngle::new(scalar.value.get()) else {
                    continue;
                };

                angle_candidates.push((angle, *record_index, scalar.value_offset));
            }
        }
        angle_candidates.sort_by(|left, right| {
            left.0
                .get()
                .total_cmp(&right.0.get())
                .then_with(|| left.1.cmp(&right.1))
                .then_with(|| left.2.cmp(&right.2))
        });
        angle_candidates.dedup();
        let [(angle, angle_record_index, angle_offset)] = angle_candidates.as_slice() else {
            return None;
        };
        let payload = exact_circular_pattern_payload(
            bytes,
            records,
            scope,
            [*count_record_index, *angle_record_index, axis_record_index],
            *count,
        );
        let [compute_option, seed_kind] = [
            payload.as_ref().map(|payload| payload.compute_option),
            payload.as_ref().map(|payload| payload.seed_kind),
        ];
        let (symmetric, suppressed) = payload
            .map(|payload| (payload.symmetric, payload.suppressed))
            .unzip();
        let axis_entity = matches!(axis, patterns::DesignCircularPatternAxis::Inline { .. })
            .then(|| exact_axis_entity(bytes, records, selection_record_index))
            .flatten();
        Some(Ok(DesignCircularPatternConstruction {
            axis_entity,
            symmetric,
            suppressed,
            compute_option,
            seed_kind,
            count: std::num::NonZeroU32::new(*count)?,
            count_record_index: *count_record_index,
            count_offset: *count_offset,
            angle: *angle,
            angle_record_index: *angle_record_index,
            angle_offset: *angle_offset,
            axis,
            axis_record_index,
            selection_record_index,
            axis_separator_flag_offset: match separator_flag_offset {
                Some(offset) => Some(u64::try_from(offset).ok()?),
                None => None,
            },
        }))
    })();
    parsed.transpose()
}

/// The entity that the entity selection at `record` names by its persistent
/// identity.
fn exact_axis_entity(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    record: u32,
) -> Option<patterns::DesignPatternAxisEntity> {
    let start = *records.offsets(record).first()?;
    let (class_tag, _) = lp_ascii_filtered_view(bytes, start, 3..=3, u8::is_ascii_digit)?;
    let at = u64::try_from(start).ok()?;
    let frame = parse_entity_selection_frame(bytes, record, at, class_tag).or_else(|| {
        parse_compact_three_record_entity_selection_frame(bytes, record, at, class_tag)
    })?;
    Some(patterns::DesignPatternAxisEntity {
        identity: Located {
            value: frame.primary_identity,
            offset: frame.primary_identity_offset,
        },
        curve: frame.secondary.map(|secondary| secondary.identity),
        curve_secondary: frame
            .secondary
            .and_then(|secondary| secondary.curve_identity),
    })
}

/// Circular pattern axis with its carrier and selection record indices.
struct CircularPatternAxisCandidate {
    axis: patterns::DesignCircularPatternAxis,
    axis_record_index: u32,
    selection_record_index: u32,
    separator_flag_offset: Option<usize>,
}

fn inline_axis_candidates(
    solved: Vec<CircularPatternAxisCandidate>,
    extended: Vec<CircularPatternAxisCandidate>,
) -> Vec<CircularPatternAxisCandidate> {
    if solved.is_empty() {
        extended
    } else {
        solved
    }
}

/// Select one circular-pattern axis, preferring the explicit solved carrier.
fn select_circular_pattern_axis(candidates: &[CircularPatternAxisCandidate]) -> Option<usize> {
    let mut inline = candidates.iter().enumerate().filter(|(_, candidate)| {
        matches!(
            candidate.axis,
            patterns::DesignCircularPatternAxis::Inline { .. }
        )
    });
    match (inline.next(), inline.next()) {
        (Some((index, _)), None) => Some(index),
        (None, None) => match candidates {
            [_] => Some(0),
            _ => None,
        },
        _ => None,
    }
}

/// Longest wrapper or seed-member list admitted in an earlier circular-pattern axis record.
const LEGACY_AXIS_LIST_LIMIT: u32 = 64;
/// Bytes from the tail of an earlier circular-pattern axis record to its paired header,
/// without the separator flag.
const LEGACY_AXIS_TAIL_LEN: usize = 52;

fn exact_legacy_circular_pattern_axis(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    start: usize,
    paired_at: usize,
    record_index: u32,
    scope: &DesignParameterScope,
) -> Result<Option<(patterns::DesignCircularPatternAxis, u32, Option<usize>)>, CodecError> {
    let parsed = (|| {
        use patterns::DesignCircularPatternAxis;

        let (class_tag, after_tag) =
            lp_ascii_filtered_view(bytes, start, 0..=2000, u8::is_ascii_graphic)?;
        if class_tag.len() != 3
            || !class_tag.bytes().all(|byte| byte.is_ascii_digit())
            || after_tag != start + 7
            || View::u32_le_at(bytes, after_tag) != Some(record_index)
            || bytes.get(start + 11..start + 21) != Some(&[0; 10])
        {
            return None;
        }
        // The earlier axis record stores a list of marked wrapper references,
        // then a list of seed-member entries (a marked seed-member reference
        // and a list of marked wrapper references), then the marked scope
        // reference. Each list starts with its u32 length.
        let marked_at = |at: usize| -> Option<u32> {
            let index = marked_record_reference(bytes, at)?;
            (bytes.get(at + 5..at + 11) == Some(&[0; 6])).then_some(index)
        };
        let mut at = start + 21;
        let mut identity_offsets = Vec::new();
        let leading_wrappers = View::u32_le_at(bytes, at)?;
        if leading_wrappers > LEGACY_AXIS_LIST_LIMIT {
            return None;
        }
        at += 4;
        for _ in 0..leading_wrappers {
            marked_at(at)?;
            identity_offsets.push(at + 1);
            at += 11;
        }
        let selection_count = View::u32_le_at(bytes, at)?;
        if selection_count == 0 || selection_count > LEGACY_AXIS_LIST_LIMIT {
            return None;
        }
        at += 4;
        let mut selection_record_index = None;
        for _ in 0..selection_count {
            let selection = marked_at(at)?;
            if !scope
                .reference_members()
                .values()
                .any(|value| value == &selection)
            {
                return None;
            }
            selection_record_index.get_or_insert(selection);
            at += 11;
            let wrapper_count = View::u32_le_at(bytes, at)?;
            if wrapper_count == 0 || wrapper_count > LEGACY_AXIS_LIST_LIMIT {
                return None;
            }
            at += 4;
            for _ in 0..wrapper_count {
                marked_at(at)?;
                identity_offsets.push(at + 1);
                at += 11;
            }
        }
        let selection_record_index = selection_record_index?;
        if marked_at(at) != Some(scope.record_index) {
            return None;
        }
        let tail_at = at + 11;
        // A record with a leading wrapper list may store `u8 1` and two zero
        // bytes between the references to the axis-record indexes plus two and
        // plus one, where the other forms store two zero bytes.
        let separator_flag_at = match paired_at.checked_sub(tail_at)? {
            LEGACY_AXIS_TAIL_LEN => None,
            len if len == LEGACY_AXIS_TAIL_LEN + 1 && leading_wrappers > 0 => Some(tail_at + 27),
            _ => return None,
        };
        let shift = usize::from(separator_flag_at.is_some());
        let separator_holds = match separator_flag_at {
            Some(flag_at) => {
                bytes.get(flag_at) == Some(&1)
                    && bytes.get(flag_at + 1..flag_at + 3) == Some(&[0; 2])
            }
            None => bytes.get(tail_at + 27..tail_at + 29) == Some(&[0; 2]),
        };
        let opaque_index = View::u32_le_at(bytes, tail_at)?;
        if opaque_index == 0
            || !View::f64_le_at(bytes, tail_at + 4)?.is_finite()
            || View::u32_le_at(bytes, tail_at + 12) != Some(opaque_index)
            || marked_record_reference(bytes, tail_at + 16) != record_index.checked_add(2)
            || bytes.get(tail_at + 21..tail_at + 27) != Some(&[0; 6])
            || !separator_holds
            || marked_record_reference(bytes, tail_at + 29 + shift) != record_index.checked_add(1)
            || bytes.get(tail_at + 34 + shift..tail_at + 40 + shift) != Some(&[0; 6])
            || bytes.get(tail_at + 40 + shift) != Some(&0)
            || marked_record_reference(bytes, tail_at + 41 + shift) != Some(scope.record_index)
            || bytes.get(tail_at + 46 + shift..tail_at + 52 + shift) != Some(&[0; 6])
        {
            return None;
        }
        let (paired_class_tag, paired_after_tag) =
            lp_ascii_filtered_view(bytes, paired_at, 0..=2000, u8::is_ascii_graphic)?;
        if paired_class_tag.len() != 3
            || !paired_class_tag.bytes().all(|byte| byte.is_ascii_digit())
            || paired_after_tag != paired_at + 7
            || View::u32_le_at(bytes, paired_after_tag) != Some(record_index)
        {
            return None;
        }
        let mut persistent_identity = None;
        let mut retained_wrappers = Vec::new();
        for offset in identity_offsets {
            let record_index = View::u32_le_at(bytes, offset)?;
            let (identity, identity_offset) =
                exact_pattern_identity_wrapper(bytes, records, record_index)?;
            if *persistent_identity.get_or_insert(identity) != identity {
                return None;
            }
            retained_wrappers.push(patterns::DesignPatternAxisWrapper {
                record_index,
                identity_offset,
            });
        }
        let persistent_identity = persistent_identity?;
        Some(Ok((
            DesignCircularPatternAxis::HistoricalEdge {
                wrappers: retained_wrappers.try_into().ok()?,
                persistent_identity,
                resolved: None,
            },
            selection_record_index,
            separator_flag_at,
        )))
    })();
    parsed.transpose()
}
fn exact_pattern_identity_wrapper(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    record_index: u32,
) -> Option<(u64, u64)> {
    let [start] = records.offsets(record_index) else {
        return None;
    };
    let start = *start;
    let (_, after_tag) = lp_ascii_filtered_view(bytes, start, 3..=3, u8::is_ascii_digit)?;
    if after_tag != start + 7
        || View::u32_le_at(bytes, after_tag) != Some(record_index)
        || bytes.get(start + 11..start + 21) != Some(&[0; 10])
        || View::u64_le_at(bytes, start + 21)? == 0
    {
        return None;
    }
    let after_asset_id = relaxed_guid_end(bytes, start + 29)?;
    let after_context_id = relaxed_guid_end(bytes, after_asset_id)?;
    if View::u32_le_at(bytes, after_context_id) != Some(2)
        || bytes.get(after_context_id + 4..after_context_id + 8) != Some(&[0; 4])
        || marked_record_reference(bytes, after_context_id + 8) != record_index.checked_add(1)
        || bytes.get(after_context_id + 13..after_context_id + 19) != Some(&[0; 6])
    {
        return None;
    }
    let nested_one_at = next_indexed_record_offset(bytes, after_context_id + 19)?;
    let (_, nested_one_tag) =
        lp_ascii_filtered_view(bytes, nested_one_at, 3..=3, u8::is_ascii_digit)?;
    if View::u32_le_at(bytes, nested_one_tag) != record_index.checked_add(1)
        || bytes.get(nested_one_at + 11..nested_one_at + 21) != Some(&[0; 10])
        || marked_record_reference(bytes, nested_one_at + 21) != record_index.checked_add(2)
        || bytes.get(nested_one_at + 26..nested_one_at + 32) != Some(&[0; 6])
    {
        return None;
    }
    let identity_at = next_indexed_record_offset(bytes, nested_one_at + 32)?;
    let (_, identity_tag) = lp_ascii_filtered_view(bytes, identity_at, 3..=3, u8::is_ascii_digit)?;
    let next_at = next_indexed_record_offset(bytes, identity_at + 29)?;
    let (_, next_tag) = lp_ascii_filtered_view(bytes, next_at, 3..=3, u8::is_ascii_digit)?;
    if View::u32_le_at(bytes, identity_tag) != record_index.checked_add(2)
        || bytes.get(identity_at + 11..identity_at + 21) != Some(&[0; 10])
        || identity_at.checked_add(29) != Some(next_at)
        || View::u32_le_at(bytes, next_tag) != record_index.checked_add(3)
    {
        return None;
    }
    Some((
        View::u64_le_at(bytes, identity_at + 21)?,
        u64::try_from(identity_at + 21).ok()?,
    ))
}

fn exact_circular_pattern_axis(
    bytes: &[u8],
    start: usize,
    paired_at: usize,
    record_index: u32,
    selection_record_index: u32,
    scope_record_index: u32,
) -> Option<patterns::DesignCircularPatternAxis> {
    use crate::layout::rectangular_pattern_compact_spacing_direction_record as plain;
    use crate::layout::rectangular_pattern_linked_extent_direction_record as linked_axis;
    use crate::layout::rectangular_pattern_linked_spacing_direction_record as linked;
    use crate::layout::rectangular_pattern_typed_compact_spacing_direction_record as typed_plain;

    // The linked form stores two references where the plain form stores two
    // zero bytes. The typed form widens each reference of the plain form.
    let (link_shift, typed) = match paired_at.checked_sub(start)? {
        plain::LEN => (0, false),
        typed_plain::LEN => (0, true),
        linked_axis::LEN => (linked_axis::LEN - plain::LEN, false),
        _ => return None,
    };
    let at = |offset: usize| {
        let references = [
            plain::SELECTION_REFERENCE,
            plain::AUXILIARY_REFERENCE,
            plain::INDEX_PLUS_TWO_REFERENCE,
            plain::INDEX_PLUS_ONE_REFERENCE,
            plain::SCOPE_REFERENCE,
        ];
        let widening = if typed {
            crate::bytes::TYPED_LOCAL_REFERENCE_LEN - PLAIN_REFERENCE_LEN
        } else {
            0
        };
        let before = references.iter().filter(|field| **field < offset).count();
        start + offset + before * widening
    };
    let reference = |field| crate::bytes::local_reference_target(bytes, field, typed);
    let links_hold = if link_shift == 0 {
        bytes.get(at(108)..at(110)) == Some(&[0; 2])
    } else {
        [linked::SELECTION_LINK_ONE, linked::SELECTION_LINK_TWO]
            .into_iter()
            .all(|link| marked_record_reference(bytes, start + link).is_some())
    };
    let tail = |offset| at(offset) + link_shift;
    let (class_tag, after_tag) =
        lp_ascii_filtered_view(bytes, start, 0..=2000, u8::is_ascii_graphic)?;
    if class_tag.len() != 3
        || !class_tag.bytes().all(|byte| byte.is_ascii_digit())
        || after_tag != start + 7
        || View::u32_le_at(bytes, after_tag) != Some(record_index)
        || bytes.get(start + 11..start + 21) != Some(&[0; 10])
        || View::u32_le_at(bytes, start + 21) != Some(8)
        || bytes.get(start + 73..start + 89) != Some(&[0; 16])
        || View::u32_le_at(bytes, start + 89)? == 0
        || View::u32_le_at(bytes, start + 93) != Some(1)
        || reference(at(plain::SELECTION_REFERENCE)) != Some(selection_record_index)
        || !links_hold
        || View::u32_le_at(bytes, tail(110)) != Some(1)
        || reference(tail(plain::AUXILIARY_REFERENCE)).is_none()
        || View::u64_le_at(bytes, tail(125)) != Some(0x0000_0004_0000_0000)
        || bytes.get(tail(133)..tail(143)) != Some(&[0; 10])
    {
        return None;
    }
    let opaque_index = View::u32_le_at(bytes, tail(143))?;
    if opaque_index == 0
        || !View::f64_le_at(bytes, tail(147))?.is_finite()
        || View::u32_le_at(bytes, tail(155)) != Some(opaque_index)
        || reference(tail(plain::INDEX_PLUS_TWO_REFERENCE)) != record_index.checked_add(2)
        || bytes.get(tail(plain::SEPARATOR_ZERO_RUN)..tail(plain::INDEX_PLUS_ONE_REFERENCE))
            != Some(&[0; 2])
        || reference(tail(plain::INDEX_PLUS_ONE_REFERENCE)) != record_index.checked_add(1)
        || bytes.get(tail(183)) != Some(&0)
        || reference(tail(plain::SCOPE_REFERENCE)) != Some(scope_record_index)
    {
        return None;
    }
    let (paired_class_tag, paired_after_tag) =
        lp_ascii_filtered_view(bytes, paired_at, 0..=2000, u8::is_ascii_graphic)?;
    if paired_class_tag.len() != 3
        || !paired_class_tag.bytes().all(|byte| byte.is_ascii_digit())
        || paired_after_tag != paired_at + 7
        || View::u32_le_at(bytes, paired_after_tag) != Some(record_index)
    {
        return None;
    }
    let origin = finite_reals_at(bytes, start + 25)?;
    let displacement = finite_reals_at(bytes, start + 49)?.map(FiniteReal::get);
    patterns::DesignCircularPatternAxis::inline(
        origin,
        u64::try_from(start.checked_add(25)?).ok()?,
        displacement,
        u64::try_from(start.checked_add(49)?).ok()?,
        View::u32_le_at(bytes, start + 89),
        u32::try_from(paired_at.checked_sub(start)?).ok(),
    )
}

fn exact_extended_circular_pattern_axis(
    bytes: &[u8],
    start: usize,
    paired_at: usize,
    record_index: u32,
    selection_record_index: u32,
    scope_record_index: u32,
) -> Option<patterns::DesignCircularPatternAxis> {
    use crate::layout::circular_pattern_axis_record as circular;
    use crate::layout::circular_pattern_linked_axis_record as linked_circular;
    use crate::layout::rectangular_pattern_spacing_direction_record as spacing;

    match paired_at.checked_sub(start)? {
        circular::LEN
            if View::u32_le_at(bytes, start + circular::CONTROL)
                == Some(circular::CONTROL_VALUE) => {}
        spacing::LEN | linked_circular::LEN => {}
        _ => return None,
    }
    let record = exact_pattern_direction_frame(
        bytes,
        start,
        paired_at,
        record_index,
        selection_record_index,
        scope_record_index,
        true,
    )
    .filter(|record| record.selection_kind == 8)?;
    patterns::DesignCircularPatternAxis::inline(
        record.origin,
        record.origin_offset,
        record.displacement.map(FiniteReal::get),
        record.displacement_offset,
        Some(record.entity_kind),
        u32::try_from(paired_at.checked_sub(start)?).ok(),
    )
}

/// Fixed fields of a circular distribution block and the place of its entries.
struct CircularDistribution {
    compute_option: Located<u32>,
    seed_kind: Located<u32>,
    entries: usize,
    entries_at: usize,
}

/// The circular distribution block at `at`. The older form has no zero run and
/// no sentinel.
fn circular_distribution(bytes: &[u8], at: usize) -> Option<CircularDistribution> {
    use crate::layout::circular_pattern_older_payload_distribution as older;
    use crate::layout::circular_pattern_payload_distribution as current;
    /// Largest Compute option: `0` Optimized, `1` Identical, `2` Adjust.
    const LAST_COMPUTE_OPTION: u32 = 2;

    let controls = |compute_option: usize, fixed_one: usize| {
        View::u32_le_at(bytes, at + compute_option)
            .is_some_and(|option| option <= LAST_COMPUTE_OPTION)
            && bytes.get(at + fixed_one) == Some(&1)
    };
    let [compute_option, seed_kind, entry_count, len] =
        if bytes.get(at + current::ZERO_RUN..at + current::COMPUTE_OPTION) == Some(&[0; 8])
            && View::u32_le_at(bytes, at + current::SENTINEL) == Some(u32::MAX)
            && controls(current::COMPUTE_OPTION, current::FIXED_ONE)
        {
            [
                current::COMPUTE_OPTION,
                current::SEED_KIND,
                current::ENTRY_COUNT,
                current::LEN,
            ]
        } else if controls(older::COMPUTE_OPTION, older::FIXED_ONE) {
            [
                older::COMPUTE_OPTION,
                older::SEED_KIND,
                older::ENTRY_COUNT,
                older::LEN,
            ]
        } else {
            return None;
        };
    let word = |field: usize| {
        Some(Located {
            value: View::u32_le_at(bytes, at + field)?,
            offset: u64::try_from(at + field).ok()?,
        })
    };
    Some(CircularDistribution {
        compute_option: word(compute_option)?,
        seed_kind: word(seed_kind)?,
        entries: usize::try_from(View::u32_le_at(bytes, at + entry_count)?).ok()?,
        entries_at: at + len,
    })
}

/// The controls of a circular-pattern payload.
struct CircularPatternPayload {
    symmetric: Located<bool>,
    suppressed: Located<Vec<u32>>,
    compute_option: Located<u32>,
    seed_kind: Located<u32>,
}

/// The controls of the one pattern payload that names the count owner, the total-angle owner, and the axis
/// record of `scope`. The payload reads only when its reference, entry, and
/// instance runs end at the suffix, and each key is distinct and names an
/// instance other than the seed.
fn exact_circular_pattern_payload(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    scope: &DesignParameterScope,
    [count_owner, angle_owner, axis]: [u32; 3],
    count: u32,
) -> Option<CircularPatternPayload> {
    use crate::layout::circular_pattern_payload_prefix as prefix;
    use crate::layout::rectangular_pattern_payload_suffix as suffix;
    const ENTRY_LEN: usize = 16;

    let mut found = None;
    for (_, offsets) in records.records() {
        for &start in offsets {
            if bytes.get(start + prefix::ZERO_RUN..start + prefix::SYMMETRIC) != Some(&[0; 10]) {
                continue;
            }
            // One payload spells each of its references the same way.
            let typed =
                crate::bytes::typed_local_reference_target(bytes, start + prefix::ANGLE_OWNER)
                    .is_some();
            let reference_len = if typed {
                crate::bytes::TYPED_LOCAL_REFERENCE_LEN
            } else {
                PLAIN_REFERENCE_LEN
            };
            let widening = reference_len - PLAIN_REFERENCE_LEN;
            let reference = |field| crate::bytes::local_reference_target(bytes, field, typed);
            if reference(start + prefix::ANGLE_OWNER) != Some(angle_owner)
                || reference(start + prefix::AXIS + widening) != Some(axis)
            {
                continue;
            }
            let prefix_end = start + prefix::LEN + 2 * widening;
            let symmetric = match bytes.get(start + prefix::SYMMETRIC) {
                Some(0) => false,
                Some(1) => true,
                _ => continue,
            };
            let parsed = (|| {
                let references = usize::try_from(View::u32_le_at(bytes, prefix_end)?).ok()?;
                let at = references
                    .checked_mul(reference_len)?
                    .checked_add(prefix_end + 4)?;
                let block = circular_distribution(bytes, at)?;
                let instance_count_at = block
                    .entries
                    .checked_mul(ENTRY_LEN)?
                    .checked_add(block.entries_at)?;
                if View::u32_le_at(bytes, instance_count_at) != Some(count) {
                    return None;
                }
                let tail = usize::try_from(count)
                    .ok()?
                    .checked_mul(reference_len)?
                    .checked_add(instance_count_at + 4)?;
                let suppressed_at = tail + suffix::SUPPRESSED_COUNT + 3 * widening;
                let keys_at = suppressed_at + 4;
                let suppressed_count = bounded_len(
                    u64::from(View::u32_le_at(bytes, suppressed_at)?),
                    4,
                    bytes.len().checked_sub(keys_at)?,
                )?;
                let suppressed = (0..suppressed_count)
                    .map(|index| View::u32_le_at(bytes, keys_at + index * 4))
                    .collect::<Option<Vec<_>>>()?;
                if suppressed
                    .iter()
                    .enumerate()
                    .any(|(at, key)| *key < 2 || *key > count || suppressed[..at].contains(key))
                {
                    return None;
                }
                let end = keys_at.checked_add(suppressed.len().checked_mul(4)?)?;
                let seed_group = reference(tail + suffix::SEED_GROUP + 2 * widening)?;
                (reference(tail + suffix::U_COUNT) == Some(count_owner)
                    && reference(tail + suffix::SCOPE + widening) == Some(scope.record_index)
                    && scope
                        .reference_members()
                        .values()
                        .any(|index| *index == seed_group)
                    && next_indexed_record_offset(bytes, prefix_end) == Some(end))
                .then_some(CircularPatternPayload {
                    symmetric: Located {
                        value: symmetric,
                        offset: u64::try_from(start + prefix::SYMMETRIC).ok()?,
                    },
                    suppressed: Located {
                        value: suppressed,
                        offset: u64::try_from(suppressed_at).ok()?,
                    },
                    compute_option: block.compute_option,
                    seed_kind: block.seed_kind,
                })
            })();
            let Some(candidate) = parsed else {
                continue;
            };
            if found.replace(candidate).is_some() {
                return None;
            }
        }
    }
    found
}

fn exact_fixed_pattern_count(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    record_index: u32,
    scope_record_index: u32,
) -> Option<(u32, u64)> {
    let mut candidates = records
        .frames(record_index)
        .filter_map(|(start, paired_at)| {
            let (class_tag, after_tag) =
                lp_ascii_filtered_view(bytes, start, 0..=2000, u8::is_ascii_graphic)?;
            if class_tag.len() != 3
                || !class_tag.bytes().all(|byte| byte.is_ascii_digit())
                || after_tag != start + 7
                || View::u32_le_at(bytes, after_tag) != Some(record_index)
                || paired_at.checked_sub(start) != Some(99)
                || bytes.get(start + 11..start + 19) != Some(&[0; 8])
                || bytes.get(start + 19) != Some(&1)
                || View::u32_le_at(bytes, start + 20) != Some(1)
                || marked_record_reference(bytes, start + 24) != Some(scope_record_index)
                || bytes.get(start + 29..start + 40) != Some(&[0; 11])
                || marked_record_reference(bytes, start + 44) != record_index.checked_add(2)
                || bytes.get(start + 49..start + 55) != Some(&[0; 6])
                || View::u32_le_at(bytes, start + 55)? == 0
                || bytes.get(start + 59..start + 63) != Some(&[0; 4])
                || marked_record_reference(bytes, start + 63) != Some(scope_record_index)
                || bytes.get(start + 68..start + 76) != Some(&[0; 8])
                || marked_record_reference(bytes, start + 76) != record_index.checked_add(1)
                || bytes.get(start + 81..start + 88) != Some(&[0; 7])
                || marked_record_reference(bytes, start + 88) != Some(scope_record_index)
                || bytes.get(start + 93..start + 99) != Some(&[0; 6])
            {
                return None;
            }
            let count = View::u32_le_at(bytes, start + 40)?;
            (count > 0).then_some((count, u64_from_index(start + 40)))
        });
    let candidate = candidates.next()?;
    candidates.next().is_none().then_some(candidate)
}

#[cfg(test)]
mod tests;
