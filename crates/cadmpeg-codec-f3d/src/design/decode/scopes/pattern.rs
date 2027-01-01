// SPDX-License-Identifier: Apache-2.0
//! Exact rectangular and circular pattern constructions and their axes.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::convert::{f64_from_index, truncate_f64_to_u32};
use cadmpeg_core::decode::u64_from_index;
use cadmpeg_f3d_native::records::identity::{located_references, located_references_at, Located};

use super::point_direction::sole_start;
use super::shared_frames::exact_fixed_scalar;
use super::shared_frames::marked_record_reference;
use super::shared_frames::rigid_transform_at;
use super::shared_frames::MARKED_REFERENCE_LEN;
use crate::design::decode::operands::entity_selections::{
    parse_compact_three_record_entity_selection_frame, parse_entity_selection_frame,
    EntitySelectionFrame,
};
use crate::design::decode::operands::work_constructions::{
    PATH_CURVE_IDENTITY_TYPE_GUID, TRACKED_ENTITY_IDENTITY_TYPE_GUID,
};
use crate::design::decode::text::relaxed_guid_end;
use crate::design::design_feature_family;
use crate::design::DesignFeatureFamily;
use crate::metastream::next_indexed_record_offset;
use crate::metastream::IndexedRecordOffsets;
use cadmpeg_core::decode::{View, WorkBudget};
use cadmpeg_core::CodecError;
use cadmpeg_f3d_native::bytes::finite_reals_at;
use cadmpeg_f3d_native::bytes::lp_ascii_filtered_view;
use cadmpeg_f3d_native::bytes::zeros_in;
use cadmpeg_f3d_native::records::feature::patterns;
use cadmpeg_f3d_native::records::feature::patterns::DesignCircularPatternConstruction;
use cadmpeg_f3d_native::records::feature::patterns::DesignRectangularPatternConstruction;
use cadmpeg_f3d_native::records::feature::patterns::DesignRectangularPatternInstances;
use cadmpeg_f3d_native::records::feature::patterns::RectangularPatternSearchCap;
use cadmpeg_f3d_native::records::feature::scope::DesignParameterScope;
use cadmpeg_f3d_native::records::parameters::DesignParameterOwner;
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
        let [u_count, v_count, u_extent, v_extent] =
            scope.contiguous_owners(parameter_owners)?.try_into().ok()?;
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
    use crate::layout::circular_pattern_linked_axis_record as flagged;
    use crate::layout::circular_pattern_typed_linked_axis_record as typed_linked;
    use crate::layout::rectangular_pattern_direction_record as frame;
    use crate::layout::rectangular_pattern_linked_extent_direction_record as linked_extent;
    use crate::layout::rectangular_pattern_linked_spacing_direction_record as linked;
    directions.iter().filter_map(|direction| {
        let (start, end) = records.frames(direction.record_index).find(|(start, _)| {
            start
                .checked_add(frame::ORIGIN)
                .and_then(|at| u64::try_from(at).ok())
                == Some(direction.origin_offset)
        })?;
        let (links, typed) = match end.checked_sub(start)? {
            linked::LEN | linked_extent::LEN => (
                [linked::SELECTION_LINK_ONE, linked::SELECTION_LINK_TWO],
                false,
            ),
            flagged::LEN => (
                [flagged::SELECTION_LINK_ONE, flagged::SELECTION_LINK_TWO],
                false,
            ),
            typed_linked::LEN => (
                [
                    typed_linked::SELECTION_LINK_ONE,
                    typed_linked::SELECTION_LINK_TWO,
                ],
                true,
            ),
            _ => return None,
        };
        let [one, two] = links.map(|link| {
            cadmpeg_f3d_native::bytes::local_reference_target(bytes, start.checked_add(link)?, typed)
        });
        let (one, two) = (one?, two?);
        Some(crate::loss::F3dLossCode::FeatureRectangularPatternDirectionLinksNative.note(format!(
            "scope {scope} retains auxiliary selection links {one} and {two} of direction record {} in its native bytes.", direction.record_index
        )))
    }).collect()
}

pub(super) fn linked_axis_loss(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    scope: &str,
    construction: &DesignCircularPatternConstruction,
) -> Option<cadmpeg_ir::report::loss::LossNote> {
    use crate::layout::circular_pattern_linked_axis_record as linked_axis;
    use crate::layout::circular_pattern_typed_linked_axis_record as typed_axis;
    use crate::layout::rectangular_pattern_linked_extent_direction_record as linked_extent;
    if !matches!(
        construction.axis,
        patterns::DesignCircularPatternAxis::Inline { .. }
    ) {
        return None;
    }
    let axis_record = construction.axis_record_index;
    let (start, links, typed) = records.frames(axis_record).find_map(|(start, end)| {
        let (links, typed) = match end.checked_sub(start)? {
            linked_axis::LEN => (
                [
                    linked_axis::SELECTION_LINK_ONE,
                    linked_axis::SELECTION_LINK_TWO,
                ],
                false,
            ),
            linked_extent::LEN => (
                [
                    linked_extent::SELECTION_LINK_ONE,
                    linked_extent::SELECTION_LINK_TWO,
                ],
                false,
            ),
            typed_axis::LEN => (
                [
                    typed_axis::SELECTION_LINK_ONE,
                    typed_axis::SELECTION_LINK_TWO,
                ],
                true,
            ),
            _ => return None,
        };
        Some((start, links, typed))
    })?;
    let targets = links
        .iter()
        .filter_map(|link| {
            cadmpeg_f3d_native::bytes::local_reference_target(
                bytes,
                start.checked_add(*link)?,
                typed,
            )
        })
        .map(|target| target.to_string())
        .collect::<Vec<_>>();
    Some(
        crate::loss::F3dLossCode::FeatureCircularPatternAxisLinksNative.note(format!(
            "scope {scope} retains the auxiliary selection links of axis record {axis_record} in its native bytes; they name records [{}].",
            targets.iter().collect::<crate::loss::named_records::NamedRecords>()
        )),
    )
}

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
                    selection_entity: selection_entity(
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

fn selection_entity(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    stream_types: &crate::design::decode::meta::StreamTypes<'_>,
    record: u32,
) -> Option<patterns::DesignPatternAxisEntity> {
    if stream_types.get(u64::from(record)) != Some((DIRECTION_SELECTION_TYPE_GUID, 1)) {
        return None;
    }
    let names_curve = match stream_types.get(u64::from(record.checked_add(3)?))? {
        (TRACKED_ENTITY_IDENTITY_TYPE_GUID, 0) => false,
        (PATH_CURVE_IDENTITY_TYPE_GUID, 0) => true,
        _ => return None,
    };
    let start = sole_start(bytes, records, record)?;
    let (class_tag, _) = lp_ascii_filtered_view(bytes, start, 3..=3, u8::is_ascii_digit)?;
    let frame = parse_entity_selection_frame(bytes, record, u64::try_from(start).ok()?, class_tag)?;
    (frame.secondary.is_some() == names_curve).then(|| pattern_axis_entity(&frame))
}

fn pattern_axis_entity(frame: &EntitySelectionFrame) -> patterns::DesignPatternAxisEntity {
    patterns::DesignPatternAxisEntity {
        identity: Located {
            value: frame.primary_identity,
            offset: frame.primary_identity_offset,
        },
        curve: frame.secondary.map(|secondary| secondary.identity),
        curve_secondary: frame
            .secondary
            .and_then(|secondary| secondary.curve_identity),
    }
}

fn exact_rectangular_pattern_direction(
    bytes: &[u8],
    start: usize,
    paired_at: usize,
    record_index: u32,
    selection_record_index: u32,
    scope_record_index: u32,
) -> Option<patterns::DesignRectangularPatternDirection> {
    // `direction` admits the entity kinds of a linear direction.
    exact_pattern_direction_frame(
        bytes,
        start,
        paired_at,
        record_index,
        selection_record_index,
        scope_record_index,
        false,
    )
    .filter(|record| record.direction().is_some())
}

fn exact_circular_pattern_axis(
    bytes: &[u8],
    start: usize,
    paired_at: usize,
    record_index: u32,
    selection_record_index: u32,
    scope_record_index: u32,
) -> Option<patterns::DesignCircularPatternAxis> {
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
    use crate::layout::circular_pattern_typed_linked_axis_record as typed_linked;
    use crate::layout::rectangular_pattern_compact_extent_direction_record as compact_extent;
    use crate::layout::rectangular_pattern_compact_spacing_direction_record as compact;
    use crate::layout::rectangular_pattern_direction_record as frame;
    use crate::layout::rectangular_pattern_linked_extent_direction_record as linked_extent;
    use crate::layout::rectangular_pattern_linked_spacing_direction_record as linked;
    use crate::layout::rectangular_pattern_spacing_direction_record as spacing;
    use crate::layout::rectangular_pattern_typed_compact_spacing_direction_record as typed_compact;
    const _: () = assert!(
        frame::INDEX_PLUS_TWO_REFERENCE + 11 == frame::SEPARATOR_FLAG
            && frame::SEPARATOR_FLAG + 1 == frame::SEPARATOR_ZERO_RUN
            && frame::SEPARATOR_ZERO_RUN + 2 == frame::INDEX_PLUS_ONE_REFERENCE
            && frame::INDEX_PLUS_ONE_REFERENCE + 11 == frame::SCOPE_SEPARATOR
            && frame::SCOPE_SEPARATOR + 1 == frame::SCOPE_REFERENCE
            && compact::INDEX_PLUS_TWO_REFERENCE + 11 == compact::SEPARATOR_ZERO_RUN
            && compact::SEPARATOR_ZERO_RUN + 2 == compact::INDEX_PLUS_ONE_REFERENCE
            && linked_extent::INDEX_PLUS_TWO_REFERENCE + 11 == linked_extent::SEPARATOR_ZERO_RUN
            && linked_extent::SEPARATOR_ZERO_RUN + 2 == linked_extent::INDEX_PLUS_ONE_REFERENCE
    );

    let entity_kind = View::u32_le_at(bytes, start.checked_add(frame::ENTITY_KIND)?)?;
    let length = paired_at.checked_sub(start)?;
    let typed_links = length == typed_linked::LEN;
    let typed = typed_links || length == typed_compact::LEN;
    let length = if typed_links {
        linked_extent::LEN
    } else if typed {
        compact::LEN
    } else {
        length
    };
    let unflagged = || {
        start
            .checked_add(spacing::SPACING_FLAG)
            .and_then(|at| bytes.get(at))
            == Some(&0)
    };
    let shift: usize = match (length, entity_kind) {
        (spacing::LEN, 7 | 8 | 10) if unflagged() => 1,
        (
            spacing::LEN,
            patterns::AXIS_OF_FACE
            | patterns::AXIS_OF_CIRCULAR_EDGE
            | patterns::AXIS_OF_CIRCULAR_SKETCH_CURVE,
        ) if circular_axis && unflagged() => 1,
        (circular::LEN, circular::CONTROL_VALUE) if circular_axis => 0,
        (linked_circular::LEN, circular::CONTROL_VALUE) if circular_axis && unflagged() => 1,
        (linked_circular::LEN, 7 | 8 | 10) if !circular_axis && unflagged() => 1,
        (compact::LEN | linked_extent::LEN, 1..) if circular_axis => 0,
        (
            frame::LEN | compact::LEN | compact_extent::LEN | linked::LEN | linked_extent::LEN,
            7 | 8 | 10,
        ) if !circular_axis => 0,
        _ => return None,
    };
    let circular_links = length == linked_circular::LEN;
    let compact_spacing = length == compact::LEN;
    let linked_unflagged = length == linked_extent::LEN;
    let linked_record = length == linked::LEN || linked_unflagged;
    let extent_form = length == compact_extent::LEN || linked_record;
    let widening =
        const { cadmpeg_f3d_native::bytes::TYPED_LOCAL_REFERENCE_LEN - PLAIN_REFERENCE_LEN };
    let widened = |plain: usize| -> Option<usize> {
        let references: &[usize] = if typed_links {
            &[
                linked_extent::SELECTION_REFERENCE,
                linked_extent::SELECTION_LINK_ONE,
                linked_extent::SELECTION_LINK_TWO,
                linked_extent::AUXILIARY_REFERENCE,
                linked_extent::INDEX_PLUS_TWO_REFERENCE,
                linked_extent::INDEX_PLUS_ONE_REFERENCE,
                linked_extent::SCOPE_REFERENCE,
            ]
        } else {
            &[
                compact::SELECTION_REFERENCE,
                compact::AUXILIARY_REFERENCE,
                compact::INDEX_PLUS_TWO_REFERENCE,
                compact::INDEX_PLUS_ONE_REFERENCE,
                compact::SCOPE_REFERENCE,
            ]
        };
        let before = references.iter().filter(|at| **at < plain).count();
        let extra = if typed {
            before.checked_mul(widening)?
        } else {
            0_usize
        };
        start.checked_add(plain)?.checked_add(extra)
    };
    let reference = |at| cadmpeg_f3d_native::bytes::local_reference_target(bytes, at, typed);
    let at = |offset: usize| -> Option<usize> {
        let plain = if circular_links && offset >= frame::AUXILIARY_COUNT {
            offset
                .checked_add(const { linked_circular::AUXILIARY_COUNT - frame::AUXILIARY_COUNT })?
        } else if circular_links && offset >= frame::NEGATIVE_ONES {
            offset.checked_add(const { linked_circular::NEGATIVE_ONES - frame::NEGATIVE_ONES })?
        } else if linked_unflagged && offset >= frame::INDEX_PLUS_ONE_REFERENCE {
            offset.checked_sub(
                const { frame::INDEX_PLUS_ONE_REFERENCE - linked_extent::INDEX_PLUS_ONE_REFERENCE },
            )?
        } else if linked_record && offset >= frame::AUXILIARY_COUNT {
            offset.checked_sub(const { frame::AUXILIARY_COUNT - linked::AUXILIARY_COUNT })?
        } else if extent_form && offset >= frame::SELECTION_COUNT {
            offset
                .checked_sub(const { frame::SELECTION_COUNT - compact_extent::SELECTION_COUNT })?
        } else if compact_spacing && offset >= frame::INDEX_PLUS_ONE_REFERENCE {
            offset.checked_sub(
                const { frame::INDEX_PLUS_ONE_REFERENCE - compact::INDEX_PLUS_ONE_REFERENCE },
            )?
        } else if compact_spacing && offset >= frame::SELECTION_COUNT {
            offset.checked_sub(const { frame::SELECTION_COUNT - compact::SELECTION_COUNT })?
        } else {
            offset.checked_add(shift)?
        };
        widened(plain)
    };
    let header = start.checked_add(frame::INDEXED_HEADER)?;
    let (class_tag, after_tag) =
        lp_ascii_filtered_view(bytes, header, 0..=2000, u8::is_ascii_graphic)?;
    let selection_kind = View::u32_le_at(bytes, start.checked_add(frame::SELECTION_KIND)?)?;
    if class_tag.len() != 3
        || !class_tag.bytes().all(|byte| byte.is_ascii_digit())
        || after_tag != header.checked_add(7_usize)?
        || View::u32_le_at(bytes, after_tag) != Some(record_index)
        || bytes
            .get(start.checked_add(frame::ZERO_RUN_10)?..start.checked_add(frame::SELECTION_KIND)?)
            != Some(&[0; 10])
        || !matches!(selection_kind, 8 | 16)
        || bytes.get(start.checked_add(frame::ZERO_RUN_16)?..start.checked_add(frame::ENTITY_KIND)?)
            != Some(&[0; 16])
        || (!compact_spacing
            && !extent_form
            && (0_usize..3_usize).any(|lane| {
                let Some(lane_at) = at(frame::NEGATIVE_ONES).and_then(|base| {
                    lane.checked_mul(8_usize)
                        .and_then(|off| base.checked_add(off))
                }) else {
                    return true;
                };
                View::f64_le_at(bytes, lane_at) != Some(-1.0)
            }))
        || View::u32_le_at(bytes, at(frame::SELECTION_COUNT)?) != Some(1)
        || reference(at(frame::SELECTION_REFERENCE)?) != Some(selection_record_index)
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
            .any(|offset| widened(offset).and_then(reference).is_none())
        } else {
            bytes.get(at(frame::ZERO_RUN_2)?..at(frame::AUXILIARY_COUNT)?) != Some(&[0; 2])
        }
        || View::u32_le_at(bytes, at(frame::AUXILIARY_COUNT)?) != Some(1)
        || reference(at(frame::AUXILIARY_REFERENCE)?).is_none()
        || View::u64_le_at(bytes, at(frame::ROLE)?) != Some(0x0000_0004_0000_0000)
        || bytes.get(at(frame::ZERO_RUN_AFTER_ROLE)?..at(frame::OPAQUE_INDEX)?) != Some(&[0; 10])
    {
        return None;
    }
    let opaque_index = View::u32_le_at(bytes, at(frame::OPAQUE_INDEX)?)?;
    if opaque_index == 0
        || !View::f64_le_at(bytes, at(frame::OPAQUE_SCALAR)?)?.is_finite()
        || View::u32_le_at(bytes, at(frame::OPAQUE_INDEX_REPEAT)?) != Some(opaque_index)
    {
        return None;
    }
    let close = crate::design::decode::operands::tail_marker::exact_selection_close(
        bytes,
        at(frame::INDEX_PLUS_TWO_REFERENCE)?,
        record_index,
        scope_record_index,
        Some(paired_at),
    )?;
    let expected_separator: &[u8] = if compact_spacing || linked_unflagged {
        &[0, 0]
    } else {
        &[1, 0, 0]
    };
    if close.separator != expected_separator {
        return None;
    }
    let (paired_class_tag, paired_after_tag) =
        lp_ascii_filtered_view(bytes, paired_at, 0..=2000, u8::is_ascii_graphic)?;
    if paired_class_tag.len() != 3
        || !paired_class_tag.bytes().all(|byte| byte.is_ascii_digit())
        || paired_after_tag != paired_at.checked_add(7_usize)?
        || View::u32_le_at(bytes, paired_after_tag) != Some(record_index)
    {
        return None;
    }
    let origin_at = start.checked_add(frame::ORIGIN)?;
    let displacement_at = start.checked_add(frame::DISPLACEMENT)?;
    Some(patterns::DesignRectangularPatternDirection {
        record_index,
        selection_record_index,
        selection_kind,
        entity_kind,
        origin: finite_reals_at(bytes, origin_at)?,
        origin_offset: u64::try_from(origin_at).ok()?,
        displacement: finite_reals_at(bytes, displacement_at)?,
        displacement_offset: u64::try_from(displacement_at).ok()?,
        selection_entity: None,
    })
}

/// Spelling of a pattern payload.
#[derive(Clone, Copy)]
pub(super) struct PayloadForm {
    older: bool,
    /// Each reference is a 51-byte typed local reference.
    pub(super) typed: bool,
}

impl PayloadForm {
    /// The form of a path-pattern payload.
    pub(super) fn path(typed: bool) -> Self {
        Self {
            older: false,
            typed,
        }
    }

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

    pub(super) fn reference_len(self) -> usize {
        if self.typed {
            cadmpeg_f3d_native::bytes::TYPED_LOCAL_REFERENCE_LEN
        } else {
            PLAIN_REFERENCE_LEN
        }
    }

    pub(super) fn reference(self, bytes: &[u8], at: usize) -> Option<u32> {
        cadmpeg_f3d_native::bytes::local_reference_target(bytes, at, self.typed)
    }

    pub(super) fn widened(self, offset: usize, references: &[usize]) -> usize {
        let before = references.iter().filter(|at| **at < offset).count();
        let ref_len = self.reference_len();
        let widening = if ref_len >= PLAIN_REFERENCE_LEN {
            ref_len.abs_diff(PLAIN_REFERENCE_LEN)
        } else {
            0_usize
        };
        match before
            .checked_mul(widening)
            .and_then(|delta| offset.checked_add(delta))
        {
            Some(value) => value,
            None => usize::MAX,
        }
    }

    fn prefix(self, offset: usize) -> Option<usize> {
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
            const { prefix::V_DIRECTION - older::V_DIRECTION }
        } else {
            0_usize
        };
        self.widened(offset, &references).checked_sub(shorter)
    }

    fn block(self, offset: usize) -> Option<usize> {
        use crate::layout::rectangular_pattern_older_payload_distribution as older;
        use crate::layout::rectangular_pattern_payload_distribution as block;
        if !self.older {
            Some(offset)
        } else if offset >= block::DISTANCE_TYPE {
            offset.checked_sub(const { block::DISTANCE_TYPE - older::DISTANCE_TYPE })
        } else {
            offset.checked_sub(const { block::COMPUTE_OPTION - older::COMPUTE_OPTION })
        }
    }

    pub(super) fn suffix(self, offset: usize) -> usize {
        use crate::layout::rectangular_pattern_payload_suffix as suffix;
        self.widened(
            offset,
            &[suffix::U_COUNT, suffix::SCOPE, suffix::SEED_GROUP],
        )
    }
}

/// Largest Compute option: `0` Optimized, `1` Identical, `2` Adjust.
pub(super) const LAST_COMPUTE_OPTION: u32 = 2;

/// The distribution block of a pattern payload and its instance run. A circular
/// pattern states the total angle, so that its extent flag is true.
struct DistributionBlock {
    compute_option: Located<u32>,
    seed_kind: Located<u32>,
    total_extent: Located<bool>,
    instances: u32,
    instances_at: usize,
    /// End of the instance run, where the payload suffix starts.
    tail: usize,
}

/// The distribution block whose fixed fields follow the body references that
/// end at `at` plus `shift` bytes of the zero run.
fn distribution_block(
    bytes: &[u8],
    at: usize,
    shift: usize,
    form: PayloadForm,
) -> Option<DistributionBlock> {
    use crate::layout::rectangular_pattern_payload_distribution as block;
    const ENTRY_LEN: usize = 16;

    let field = |offset: usize| at.checked_add(form.block(offset)?);
    let word = |offset: usize| {
        let word_at = field(offset)?;
        Some(Located {
            value: View::u32_le_at(bytes, word_at)?,
            offset: u64::try_from(word_at).ok()?,
        })
    };
    let compute_option = word(block::COMPUTE_OPTION)?;
    let zero_start = at.checked_add(block::ZERO_RUN)?.checked_add(shift)?;
    let holds = zeros_in(bytes, zero_start..field(block::COMPUTE_OPTION)?)
        && compute_option.value <= LAST_COMPUTE_OPTION
        && (form.older
            || View::u32_le_at(bytes, at.checked_add(block::SENTINEL)?) == Some(u32::MAX));
    if !holds {
        return None;
    }
    let total_extent = match bytes.get(field(block::DISTANCE_TYPE)?)? {
        0 => false,
        1 => true,
        _ => return None,
    };
    let instance_count_at = usize::try_from(word(block::ENTRY_COUNT)?.value)
        .ok()?
        .checked_mul(ENTRY_LEN)?
        .checked_add(field(block::LEN)?)?;
    let instances = View::u32_le_at(bytes, instance_count_at)?;
    let instances_at = instance_count_at.checked_add(4_usize)?;
    Some(DistributionBlock {
        compute_option,
        seed_kind: word(block::SEED_KIND)?,
        total_extent: Located {
            value: total_extent,
            offset: u64::try_from(field(block::DISTANCE_TYPE)?).ok()?,
        },
        instances,
        instances_at,
        tail: usize::try_from(instances)
            .ok()?
            .checked_mul(form.reference_len())?
            .checked_add(instances_at)?,
    })
}

/// The distribution blocks that the bytes after the body references can state.
/// The references end at `at` plus the offset of the zero run. The run has
/// eight bytes, or four in the short form. The sentinel and the distance type
/// after the seed kind admit at most one of the two. The older payload form has
/// no run.
fn distribution_blocks(
    bytes: &[u8],
    at: usize,
    form: PayloadForm,
) -> impl Iterator<Item = DistributionBlock> + '_ {
    const FOUR_ZERO_SHIFT: usize = 4;

    let shifts: &[usize] = if form.older {
        &[0]
    } else {
        &[0, FOUR_ZERO_SHIFT]
    };
    shifts
        .iter()
        .filter_map(move |&shift| distribution_block(bytes, at.checked_sub(shift)?, shift, form))
}

/// The keys of the suppressed instances in the payload suffix at `tail`. The
/// suffix names the owner of the instance count, `scope`, and a seed group of
/// `scope`, and its keys end at `end`.
fn payload_suffix(
    bytes: &[u8],
    tail: usize,
    end: usize,
    form: PayloadForm,
    scope: &DesignParameterScope,
    count_owner: u32,
) -> Option<Located<Vec<u32>>> {
    use crate::layout::rectangular_pattern_payload_suffix as suffix;

    let keys_len = end
        .checked_sub(tail)?
        .checked_sub(form.suffix(suffix::LEN))?;
    let count_at = tail.checked_add(form.suffix(suffix::SUPPRESSED_COUNT))?;
    let named = |offset| form.reference(bytes, tail.checked_add(form.suffix(offset))?);
    let count = usize::try_from(View::u32_le_at(bytes, count_at)?).ok()?;
    if count.checked_mul(4)? != keys_len
        || named(suffix::U_COUNT) != Some(count_owner)
        || named(suffix::SCOPE) != Some(scope.record_index)
    {
        return None;
    }
    let seed_group = named(suffix::SEED_GROUP)?;
    if !scope.names_record(seed_group) {
        return None;
    }
    suppressed_keys(bytes, count_at).map(|(keys, _)| keys)
}

/// The counted instance keys at `count_at` that end a pattern payload, and the
/// end of the last one.
pub(super) fn suppressed_keys(bytes: &[u8], count_at: usize) -> Option<(Located<Vec<u32>>, usize)> {
    let count = usize::try_from(View::u32_le_at(bytes, count_at)?).ok()?;
    let first = count_at.checked_add(4)?;
    let end = first.checked_add(count.checked_mul(4)?)?;
    let keys = bytes.get(first..end)?;
    Some((
        Located {
            value: (0..count)
                .map(|ordinal| View::u32_le_at(keys, ordinal.checked_mul(4_usize)?))
                .collect::<Option<Vec<_>>>()?,
            offset: u64::try_from(count_at).ok()?,
        },
        end,
    ))
}

/// A rectangular-pattern payload with the offsets of its record, its end, and
/// its suffix, and the keys of the suffix.
struct PayloadFrame {
    record_index: u32,
    start: usize,
    end: usize,
    tail: usize,
    form: PayloadForm,
    suppressed: Located<Vec<u32>>,
}

fn payload_prefix_links(
    bytes: &[u8],
    start: usize,
    form: PayloadForm,
    owners: [u32; 4],
    u_direction: Option<u32>,
) -> bool {
    use crate::layout::rectangular_pattern_payload_prefix as prefix;

    let at = |offset| start.checked_add(form.prefix(offset)?);
    let zero = |from: Option<usize>, to: Option<usize>| match (from, to) {
        (Some(from), Some(to)) => zeros_in(bytes, from..to),
        _ => false,
    };
    let tail_holds = if form.older {
        zero(at(prefix::ZERO_TAIL), at(prefix::V_DIRECTION))
    } else {
        zero(at(prefix::ZERO_TAIL), at(prefix::SENTINEL))
            && at(prefix::SENTINEL).and_then(|at| View::u32_le_at(bytes, at)) == Some(u32::MAX)
    };
    tail_holds
        && zero(at(prefix::ZERO_HEAD), at(prefix::FLAG))
        && at(prefix::FLAG).and_then(|offset| bytes.get(offset)) == Some(&1)
        && at(prefix::COUNT).and_then(|offset| View::u32_le_at(bytes, offset)) == Some(2)
        && zero(at(prefix::ZERO_MIDDLE), at(prefix::V_COUNT))
        && [prefix::SYMMETRIC, prefix::SYMMETRIC_TWO]
            .into_iter()
            .all(|offset| matches!(at(offset).and_then(|offset| bytes.get(offset)), Some(0 | 1)))
        && [
            (prefix::U_COUNT, owners[0]),
            (prefix::V_COUNT, owners[1]),
            (prefix::U_DISTANCE, owners[2]),
            (prefix::V_DISTANCE, owners[3]),
            (prefix::V_COUNT_REPEAT, owners[1]),
        ]
        .into_iter()
        .chain(u_direction.map(|index| (prefix::U_DIRECTION, index)))
        .all(|(offset, index)| {
            at(offset).and_then(|offset| form.reference(bytes, offset)) == Some(index)
        })
}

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
            let block = start.checked_add(form.prefix(prefix::LEN)?)?;
            let end = next_indexed_record_offset(bytes, block)?;
            let Some(length) = end.checked_sub(start) else {
                continue;
            };
            let longest = u64::try_from(length / 4).ok()?.min(
                u64::from(construction.u_count()).checked_mul(u64::from(construction.v_count()))?,
            );
            for keys in 0..=longest {
                let Some((tail, suppressed)) = (|| {
                    let keys = usize::try_from(keys).ok()?.checked_mul(4)?;
                    let tail = end.checked_sub(form.suffix(suffix::LEN).checked_add(keys)?)?;
                    let suppressed = (tail >= block)
                        .then(|| payload_suffix(bytes, tail, end, form, scope, owners[0]))??;
                    Some((tail, suppressed))
                })() else {
                    continue;
                };
                frames.push(PayloadFrame {
                    record_index,
                    start,
                    end,
                    tail,
                    form,
                    suppressed,
                });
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
) -> Option<cadmpeg_f3d_native::records::identity::Located<[FiniteReal; 3]>> {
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
        let at = start.checked_add(form.prefix(prefix::V_DIRECTION)?)?;
        let Some(value) = finite_reals_at::<3>(bytes, at) else {
            continue;
        };
        cadmpeg_ir::scalar::UnitVector3::normalized(cadmpeg_ir::math::Vector3::from(
            value.map(FiniteReal::get),
        ))?;
        let candidate = cadmpeg_f3d_native::records::identity::Located {
            value,
            offset: u64::try_from(at).ok()?,
        };
        if found.replace(candidate).is_some() {
            return None;
        }
    }
    found
}

fn instance_references_omit_only_the_seed(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    (payload, form): (u32, PayloadForm),
    references: &[u32],
    counts: [u32; 2],
) -> bool {
    use crate::layout::rectangular_pattern_instance_record as instance;

    let position = |record_index: u32| {
        let &[start] = records.offsets(record_index) else {
            return None;
        };
        if !zeros_in(
            bytes,
            start.checked_add(instance::ZERO_RUN)?..start.checked_add(instance::KEY)?,
        ) || form.reference(bytes, start.checked_add(instance::PAYLOAD)?) != Some(payload)
            || next_indexed_record_offset(bytes, start.checked_add(instance::ZERO_RUN)?)
                != start.checked_add(form.widened(instance::LEN, &[instance::PAYLOAD]))
        {
            return None;
        }
        let key = View::u32_le_at(bytes, start.checked_add(instance::KEY)?)?;
        patterns::suppressed_instance_position(key)
            .filter(|&[u, v]| [u, v] != [0, 0] && u < counts[0] && v < counts[1])
    };
    let positions = references
        .iter()
        .map(|record_index| position(*record_index))
        .collect::<Option<std::collections::BTreeSet<_>>>();
    let others = u64::from(counts[0])
        .checked_mul(u64::from(counts[1]))
        .and_then(|total| total.checked_sub(1_u64));
    positions.is_some_and(|positions| {
        others.is_some_and(|others| {
            others > 0
                && positions.len() == references.len()
                && u64::try_from(positions.len()) == Ok(others)
        })
    })
}

fn exact_rectangular_pattern_distribution(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    scope: &DesignParameterScope,
    construction: &DesignRectangularPatternConstruction,
    directions: &[patterns::DesignRectangularPatternDirection],
    stream_types: &crate::design::decode::meta::StreamTypes<'_>,
) -> Option<patterns::DesignRectangularPatternDistribution> {
    use crate::layout::rectangular_pattern_payload_distribution as layout;
    use crate::layout::rectangular_pattern_payload_prefix as prefix;

    let first = directions.first().map(|direction| direction.record_index);
    let v_direction = first.filter(|_| {
        directions.len() == 1 && construction.u_count() == 1 && construction.v_count() > 1
    });
    let u_direction = first.filter(|_| v_direction.is_none());
    let mut frames =
        rectangular_pattern_payload_frames(bytes, records, scope, construction, u_direction)?
            .into_iter();
    let PayloadFrame {
        record_index,
        start,
        end,
        tail,
        form,
        suppressed,
    } = frames.next().filter(|_| frames.next().is_none())?;
    let reference_len = form.reference_len();
    let after_prefix = start.checked_add(form.prefix(prefix::LEN)?)?;
    let head = match bytes.get(after_prefix)? {
        0 if v_direction.is_none() || construction.secondary_direction().is_some() => {
            after_prefix.checked_add(1_usize)?
        }
        1 => {
            let named = form.reference(bytes, after_prefix)?;
            if v_direction.is_some_and(|v_direction| v_direction != named) {
                return None;
            }
            after_prefix.checked_add(reference_len)?
        }
        _ => return None,
    };
    let body_count_at = head.checked_add(layout::BODY_COUNT)?;
    let (bodies, bodies_end) = located_references_at(bytes.get(..end)?, body_count_at, form.typed)?;
    let block_at = bodies_end.checked_sub(layout::ZERO_RUN)?;
    let mut untyped_body_references = 0_u32;
    for body in &bodies {
        let is_browser_node =
            stream_types
                .get(u64::from(body.value))
                .is_some_and(|(type_guid, _)| {
                    type_guid.eq_ignore_ascii_case(
                        cadmpeg_f3d_native::records::presentation::BROWSER_NODE_TYPE_GUID,
                    )
                });
        if !is_browser_node {
            untyped_body_references = untyped_body_references.checked_add(1)?;
        }
    }
    let block = distribution_blocks(bytes, block_at, form).find(|block| block.tail == tail)?;
    let counts = [construction.u_count(), construction.v_count()];
    if Some(u64::from(block.instances)) != u64::from(counts[0]).checked_mul(u64::from(counts[1])) {
        let references = (block.instances_at..tail)
            .step_by(reference_len)
            .map(|at| form.reference(bytes, at))
            .collect::<Option<Vec<_>>>()?;
        if !instance_references_omit_only_the_seed(
            bytes,
            records,
            (record_index, form),
            &references,
            counts,
        ) {
            return None;
        }
    }
    let positions = suppressed
        .value
        .iter()
        .map(|key| patterns::suppressed_instance_position(*key))
        .collect::<Option<std::collections::BTreeSet<_>>>()?;
    if positions.len() != suppressed.value.len()
        || positions.iter().any(|&[u, v]| {
            [u, v] == [0, 0] || u >= construction.u_count() || v >= construction.v_count()
        })
    {
        return None;
    }
    let flag = |offset: usize| {
        let at = start.checked_add(form.prefix(offset)?)?;
        let value = match bytes.get(at)? {
            0 => false,
            1 => true,
            _ => return None,
        };
        Some(Located {
            value,
            offset: u64::try_from(at).ok()?,
        })
    };
    Some(patterns::DesignRectangularPatternDistribution {
        record_index,
        symmetric: flag(prefix::SYMMETRIC)?,
        symmetric_two: flag(prefix::SYMMETRIC_TWO)?,
        total_extent: block.total_extent,
        compute_option: block.compute_option,
        seed_kind: block.seed_kind,
        body_references: Located {
            value: u32::try_from(bodies.len()).ok()?,
            offset: u64::try_from(body_count_at).ok()?,
        },
        untyped_body_references,
        suppressed,
    })
}

#[derive(Debug, PartialEq)]
enum InstanceSearch {
    Resolved(Box<DesignRectangularPatternInstances>),
    Unresolved,
    Capped(RectangularPatternSearchCap),
}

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
                let last_mid = count.checked_sub(1_usize)?;
                for (ordinal, record_candidates) in candidates.get(1..last_mid)?.iter().enumerate()
                {
                    let fraction =
                        f64_from_index(ordinal.checked_add(1_usize)?)? / f64_from_index(last_mid)?;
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
                transform: cadmpeg_f3d_native::records::identity::Located {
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

type TransformCandidate = (
    cadmpeg_f3d_native::records::sketch_placement::SketchPlacementMatrix,
    u64,
);

fn exact_rigid_transform_candidates(
    bytes: &[u8],
    start: usize,
    end: usize,
) -> Option<Vec<TransformCandidate>> {
    const ONE_F64_LE: [u8; 8] = [0, 0, 0, 0, 0, 0, 0xF0, 0x3F];
    static ONE_F64_LE_FINDER: std::sync::LazyLock<memchr::memmem::Finder<'static>> =
        std::sync::LazyLock::new(|| memchr::memmem::Finder::new(&ONE_F64_LE));
    let last_exclusive = end.checked_sub(127)?;
    if start >= last_exclusive || end > bytes.len() {
        return None;
    }
    let mut candidates = Vec::new();
    // A valid transform carries exactly `1.0` at lane fifteen and a zero of
    // either sign at lanes twelve to fourteen. Locate the fixed `1.0` image
    // (it cannot overlap itself, so every occurrence surfaces) and read the
    // full sixteen-lane frame only at surviving offsets.
    for hit in ONE_F64_LE_FINDER.find_iter(bytes.get(start.checked_add(120_usize)?..end)?) {
        let offset = start.checked_add(hit)?;
        let zero_lanes_valid = (0_usize..3_usize).all(|lane| {
            let Some(at) = lane
                .checked_mul(8_usize)
                .and_then(|off| offset.checked_add(96_usize)?.checked_add(off))
            else {
                return false;
            };
            let Some(end_zero) = at.checked_add(7_usize) else {
                return false;
            };
            zeros_in(bytes, at..end_zero) && matches!(bytes.get(end_zero), Some(0 | 0x80))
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
    left: &cadmpeg_f3d_native::records::sketch_placement::SketchPlacementMatrix,
    right: &cadmpeg_f3d_native::records::sketch_placement::SketchPlacementMatrix,
) -> bool {
    (0..3).all(|row| {
        (0..3).all(|column| {
            (left[row][column] - right[row][column]).abs() <= EPS_SCOPES_SAME_TRANSFORM_BASIS_E10
        })
    })
}

fn translation_delta(
    left: &cadmpeg_f3d_native::records::sketch_placement::SketchPlacementMatrix,
    right: &cadmpeg_f3d_native::records::sketch_placement::SketchPlacementMatrix,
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
    parameter_owners: &[cadmpeg_f3d_native::records::parameters::DesignParameterOwner],
) -> Result<Option<DesignCircularPatternConstruction>, CodecError> {
    let parsed = (|| {
        if design_feature_family(&scope.kind()) != Some(DesignFeatureFamily::CircularPattern) {
            return None;
        }
        let mut inline_candidates = Vec::new();
        for (record_index, selection_record_index) in scope
            .reference_members()
            .values()
            .zip(scope.reference_members().values().skip(1))
        {
            for (start, paired_at) in records.frames(*record_index) {
                let axis = exact_circular_pattern_axis(
                    bytes,
                    start,
                    paired_at,
                    *record_index,
                    *selection_record_index,
                    scope.record_index,
                );
                inline_candidates.extend(axis.map(|axis| CircularPatternAxisCandidate {
                    axis,
                    axis_record_index: *record_index,
                    selection_record_index: *selection_record_index,
                    separator_flag_offset: None,
                }));
            }
        }
        let mut axis_candidates = most_direct_axes(inline_candidates);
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
        let owner_count_candidates = scope.owners_among(parameter_owners).filter_map(|owner| {
            if owner.local_ordinal() != 0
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
        let owner_angle_candidates = scope.owners_among(parameter_owners).filter_map(|owner| {
            (owner.local_ordinal() == 1).then_some(())?;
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

fn exact_axis_entity(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    record: u32,
) -> Option<patterns::DesignPatternAxisEntity> {
    let start = sole_start(bytes, records, record)?;
    let (class_tag, _) = lp_ascii_filtered_view(bytes, start, 3..=3, u8::is_ascii_digit)?;
    let at = u64::try_from(start).ok()?;
    let frame = parse_entity_selection_frame(bytes, record, at, class_tag).or_else(|| {
        parse_compact_three_record_entity_selection_frame(bytes, record, at, class_tag)
    })?;
    Some(pattern_axis_entity(&frame))
}

struct CircularPatternAxisCandidate {
    axis: patterns::DesignCircularPatternAxis,
    axis_record_index: u32,
    selection_record_index: u32,
    separator_flag_offset: Option<usize>,
}

impl CircularPatternAxisCandidate {
    /// Rank of the frame that states an inline axis: a solved axis, then an
    /// extended spacing frame, then the frame without a spacing flag.
    fn frame_rank(&self) -> u8 {
        use crate::layout::rectangular_pattern_spacing_direction_record as spacing;
        use crate::layout::{circular_pattern_axis_record, circular_pattern_linked_axis_record};

        let length = match self.axis {
            patterns::DesignCircularPatternAxis::Inline { record_length, .. } => record_length,
            patterns::DesignCircularPatternAxis::HistoricalEdge { .. } => None,
        };
        match length.and_then(|length| usize::try_from(length).ok()) {
            Some(circular_pattern_axis_record::LEN) => 2,
            Some(spacing::LEN | circular_pattern_linked_axis_record::LEN) => 1,
            _ => 0,
        }
    }
}

fn most_direct_axes(
    mut candidates: Vec<CircularPatternAxisCandidate>,
) -> Vec<CircularPatternAxisCandidate> {
    let lowest = candidates
        .iter()
        .map(CircularPatternAxisCandidate::frame_rank)
        .min();
    candidates.retain(|candidate| Some(candidate.frame_rank()) == lowest);
    candidates
}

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

const LEGACY_AXIS_LIST_LIMIT: usize = 64;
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

        let slice = |base: usize, from: usize, to: usize| {
            bytes.get(base.checked_add(from)?..base.checked_add(to)?)
        };
        let (class_tag, after_tag) =
            lp_ascii_filtered_view(bytes, start, 0..=2000, u8::is_ascii_graphic)?;
        if class_tag.len() != 3
            || !class_tag.bytes().all(|byte| byte.is_ascii_digit())
            || after_tag != start.checked_add(7_usize)?
            || View::u32_le_at(bytes, after_tag) != Some(record_index)
            || slice(start, 11, 21) != Some(&[0; 10])
        {
            return None;
        }
        let mut view = View::over_retained(bytes);
        view.seek(start.checked_add(21_usize)?)?;
        let wrapper_run = |view: &mut View<'_>| {
            located_references(view, false).filter(|run| run.len() <= LEGACY_AXIS_LIST_LIMIT)
        };
        let mut wrappers = wrapper_run(&mut view)?;
        let leads_with_wrappers = !wrappers.is_empty();
        let selection_count = usize::try_from(view.u32_le()?).ok()?;
        if selection_count > LEGACY_AXIS_LIST_LIMIT {
            return None;
        }
        let mut selection_record_index = None;
        for _ in 0..selection_count {
            let selection = marked_record_reference(bytes, view.position())?;
            if !scope.names_record(selection) {
                return None;
            }
            selection_record_index.get_or_insert(selection);
            view.skip(MARKED_REFERENCE_LEN)?;
            wrappers.extend(wrapper_run(&mut view).filter(|run| !run.is_empty())?);
        }
        let selection_record_index = selection_record_index?;
        let at = view.position();
        if marked_record_reference(bytes, at) != Some(scope.record_index) {
            return None;
        }
        let tail_at = at.checked_add(11_usize)?;
        // A record with a leading wrapper list may store `u8 1` and two zero
        // bytes between the references to the axis-record indexes plus two and
        // plus one, where the other forms store two zero bytes.
        let separator_flag_at = match paired_at.checked_sub(tail_at)? {
            LEGACY_AXIS_TAIL_LEN => None,
            len if len == const { LEGACY_AXIS_TAIL_LEN + 1 } && leads_with_wrappers => {
                Some(tail_at.checked_add(27_usize)?)
            }
            _ => return None,
        };
        let opaque_index = View::u32_le_at(bytes, tail_at)?;
        if opaque_index == 0
            || !View::f64_le_at(bytes, tail_at.checked_add(4_usize)?)?.is_finite()
            || View::u32_le_at(bytes, tail_at.checked_add(12_usize)?) != Some(opaque_index)
        {
            return None;
        }
        let close = crate::design::decode::operands::tail_marker::exact_selection_close(
            bytes,
            tail_at.checked_add(16_usize)?,
            record_index,
            scope.record_index,
            Some(paired_at),
        )?;
        let expected_separator: &[u8] = if separator_flag_at.is_some() {
            &[1, 0, 0]
        } else {
            &[0, 0]
        };
        if close.separator != expected_separator {
            return None;
        }
        let (paired_class_tag, paired_after_tag) =
            lp_ascii_filtered_view(bytes, paired_at, 0..=2000, u8::is_ascii_graphic)?;
        if paired_class_tag.len() != 3
            || !paired_class_tag.bytes().all(|byte| byte.is_ascii_digit())
            || paired_after_tag != paired_at.checked_add(7_usize)?
            || View::u32_le_at(bytes, paired_after_tag) != Some(record_index)
        {
            return None;
        }
        let mut persistent_identity = None;
        let mut retained_wrappers = Vec::new();
        for wrapper in wrappers {
            let record_index = wrapper.value;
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
    let slice = |base: usize, from: usize, to: usize| {
        bytes.get(base.checked_add(from)?..base.checked_add(to)?)
    };
    let (_, after_tag) = lp_ascii_filtered_view(bytes, start, 3..=3, u8::is_ascii_digit)?;
    if after_tag != start.checked_add(7_usize)?
        || View::u32_le_at(bytes, after_tag) != Some(record_index)
        || slice(start, 11, 21) != Some(&[0; 10])
        || View::u64_le_at(bytes, start.checked_add(21_usize)?)? == 0
    {
        return None;
    }
    let after_asset_id = relaxed_guid_end(bytes, start.checked_add(29_usize)?)?;
    let after_context_id = relaxed_guid_end(bytes, after_asset_id)?;
    if View::u32_le_at(bytes, after_context_id) != Some(2)
        || slice(after_context_id, 4, 8) != Some(&[0; 4])
        || marked_record_reference(bytes, after_context_id.checked_add(8_usize)?)
            != record_index.checked_add(1)
        || slice(after_context_id, 13, 19) != Some(&[0; 6])
    {
        return None;
    }
    let nested_one_at = next_indexed_record_offset(bytes, after_context_id.checked_add(19_usize)?)?;
    let (_, nested_one_tag) =
        lp_ascii_filtered_view(bytes, nested_one_at, 3..=3, u8::is_ascii_digit)?;
    if View::u32_le_at(bytes, nested_one_tag) != record_index.checked_add(1)
        || slice(nested_one_at, 11, 21) != Some(&[0; 10])
        || marked_record_reference(bytes, nested_one_at.checked_add(21_usize)?)
            != record_index.checked_add(2)
        || slice(nested_one_at, 26, 32) != Some(&[0; 6])
    {
        return None;
    }
    let identity_at = next_indexed_record_offset(bytes, nested_one_at.checked_add(32_usize)?)?;
    let (_, identity_tag) = lp_ascii_filtered_view(bytes, identity_at, 3..=3, u8::is_ascii_digit)?;
    let identity_value_at = identity_at.checked_add(21_usize)?;
    let identity_end = identity_at.checked_add(29_usize)?;
    let next_at = next_indexed_record_offset(bytes, identity_end)?;
    let (_, next_tag) = lp_ascii_filtered_view(bytes, next_at, 3..=3, u8::is_ascii_digit)?;
    if View::u32_le_at(bytes, identity_tag) != record_index.checked_add(2)
        || slice(identity_at, 11, 21) != Some(&[0; 10])
        || identity_end != next_at
        || View::u32_le_at(bytes, next_tag) != record_index.checked_add(3)
    {
        return None;
    }
    Some((
        View::u64_le_at(bytes, identity_value_at)?,
        u64::try_from(identity_value_at).ok()?,
    ))
}

struct CircularPatternPayload {
    symmetric: Located<bool>,
    suppressed: Located<Vec<u32>>,
    compute_option: Located<u32>,
    seed_kind: Located<u32>,
}

/// The controls of the one pattern payload that names the count owner, the
/// total-angle owner, and the axis record of `scope`. The payload reads only
/// when its reference, entry, and instance runs end at the suffix, and each key
/// is distinct and names an instance other than the seed.
fn exact_circular_pattern_payload(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    scope: &DesignParameterScope,
    [count_owner, angle_owner, axis]: [u32; 3],
    count: u32,
) -> Option<CircularPatternPayload> {
    use crate::layout::circular_pattern_payload_prefix as prefix;

    let mut found = None;
    for (_, offsets) in records.records() {
        for &start in offsets {
            let (Some(zero_from), Some(sym_at)) = (
                start.checked_add(prefix::ZERO_RUN),
                start.checked_add(prefix::SYMMETRIC),
            ) else {
                continue;
            };
            if bytes.get(zero_from..sym_at) != Some(&[0; 10]) {
                continue;
            }
            let Some(angle_at) = start.checked_add(prefix::ANGLE_OWNER) else {
                continue;
            };
            let form = PayloadForm {
                older: false,
                typed: cadmpeg_f3d_native::bytes::typed_local_reference_target(bytes, angle_at)
                    .is_some(),
            };
            let ref_len = form.reference_len();
            let widening = if ref_len >= PLAIN_REFERENCE_LEN {
                ref_len.abs_diff(PLAIN_REFERENCE_LEN)
            } else {
                0_usize
            };
            let Some(axis_at) = start
                .checked_add(prefix::AXIS)
                .and_then(|at| at.checked_add(widening))
            else {
                continue;
            };
            if form.reference(bytes, angle_at) != Some(angle_owner)
                || form.reference(bytes, axis_at) != Some(axis)
            {
                continue;
            }
            let Some(prefix_end) = widening
                .checked_mul(2_usize)
                .and_then(|delta| start.checked_add(prefix::LEN)?.checked_add(delta))
            else {
                continue;
            };
            let symmetric = match bytes.get(sym_at) {
                Some(0) => false,
                Some(1) => true,
                _ => continue,
            };
            let parsed = (|| {
                let references = usize::try_from(View::u32_le_at(bytes, prefix_end)?).ok()?;
                let at = references
                    .checked_mul(form.reference_len())?
                    .checked_add(prefix_end)?;
                let end = next_indexed_record_offset(bytes, prefix_end)?;
                if at > end {
                    return None;
                }
                let (block, suppressed) = [false, true].into_iter().find_map(|older| {
                    let form = PayloadForm { older, ..form };
                    distribution_blocks(bytes, at, form)
                        .filter(|block| block.total_extent.value && block.instances == count)
                        .find_map(|block| {
                            let suppressed =
                                payload_suffix(bytes, block.tail, end, form, scope, count_owner)?;
                            Some((block, suppressed))
                        })
                })?;
                let keys = &suppressed.value;
                if keys
                    .iter()
                    .enumerate()
                    .any(|(at, key)| *key < 2 || *key > count || keys[..at].contains(key))
                {
                    return None;
                }
                Some(CircularPatternPayload {
                    symmetric: Located {
                        value: symmetric,
                        offset: u64::try_from(sym_at).ok()?,
                    },
                    suppressed,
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
            let slice = |from: usize, to: usize| {
                bytes.get(start.checked_add(from)?..start.checked_add(to)?)
            };
            let (class_tag, after_tag) =
                lp_ascii_filtered_view(bytes, start, 0..=2000, u8::is_ascii_graphic)?;
            if class_tag.len() != 3
                || !class_tag.bytes().all(|byte| byte.is_ascii_digit())
                || after_tag != start.checked_add(7_usize)?
                || View::u32_le_at(bytes, after_tag) != Some(record_index)
                || paired_at.checked_sub(start) != Some(99)
                || slice(11, 19) != Some(&[0; 8])
                || bytes.get(start.checked_add(19_usize)?) != Some(&1)
                || View::u32_le_at(bytes, start.checked_add(20_usize)?) != Some(1)
                || marked_record_reference(bytes, start.checked_add(24_usize)?)
                    != Some(scope_record_index)
                || slice(29, 40) != Some(&[0; 11])
                || marked_record_reference(bytes, start.checked_add(44_usize)?)
                    != record_index.checked_add(2)
                || slice(49, 55) != Some(&[0; 6])
                || View::u32_le_at(bytes, start.checked_add(55_usize)?)? == 0
                || slice(59, 63) != Some(&[0; 4])
                || marked_record_reference(bytes, start.checked_add(63_usize)?)
                    != Some(scope_record_index)
                || slice(68, 76) != Some(&[0; 8])
                || marked_record_reference(bytes, start.checked_add(76_usize)?)
                    != record_index.checked_add(1)
                || slice(81, 88) != Some(&[0; 7])
                || marked_record_reference(bytes, start.checked_add(88_usize)?)
                    != Some(scope_record_index)
                || slice(93, 99) != Some(&[0; 6])
            {
                return None;
            }
            let count_at = start.checked_add(40_usize)?;
            let count = View::u32_le_at(bytes, count_at)?;
            (count > 0).then_some((count, u64_from_index(count_at)))
        });
    let candidate = candidates.next()?;
    candidates.next().is_none().then_some(candidate)
}

#[cfg(test)]
mod tests;
