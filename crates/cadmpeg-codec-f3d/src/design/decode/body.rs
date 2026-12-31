// SPDX-License-Identifier: Apache-2.0
//! Parse body members, bounds, bindings, and visibility.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::container::ContainerRole;
use cadmpeg_f3d_native::bytes::lp_utf16_bounded;
use cadmpeg_f3d_native::bytes::zeros_in;

use crate::container::ContainerScan;
use crate::design::decode::entity_offsets::EntityOffsets;
use crate::design::decode::text::design_record_id;
use crate::design::decode::{body_recipe_table, own_reference};
use crate::design::RECIPES;
use crate::layout::indexed_design_record_header;
use crate::layout::snapshot_body_map_plain_prefix as snapshot_prefix;
use crate::layout::snapshot_body_map_plain_tail as snapshot_tail;
use crate::loss::{named_records::NamedRecords, F3dLossCode};
use crate::metastream::next_indexed_record_offset;
use cadmpeg_asm::brep::records::BodyNativeKey;
use cadmpeg_core::decode::{bounded_len, index_from_u32, u64_from_index, View};
use cadmpeg_core::CodecError;
use cadmpeg_f3d_native::bytes::{take_reference, typed_local_reference, TYPED_LOCAL_REFERENCE_LEN};
use cadmpeg_f3d_native::history_records::fast_map::{FastMap, FastSet};
use cadmpeg_f3d_native::ids::native_stream;
use cadmpeg_f3d_native::records::{
    bodies::{BodyDisplay, DesignBodyBinding, DesignBodyBounds, DesignBodyMember},
    entity_header::{DesignEntityHeader, DESIGN_MODULE_BODY},
    recipes::{ConstructionRecipe, ConstructionRecipeKind, ConstructionRecipeSelector},
};
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::FinitePoint3;
use cadmpeg_ir::scalar::FiniteReal;
use std::collections::{HashMap, HashSet};

pub(crate) fn decode_body_members(
    scan: &ContainerScan,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Result<Vec<DesignBodyMember>, CodecError> {
    let mut out = Vec::new();
    let mut prefix = Vec::new();
    prefix.extend_from_slice(&10u32.to_le_bytes());
    prefix.extend_from_slice(b"BodiesRoot");
    prefix.extend_from_slice(&0u16.to_le_bytes());
    prefix.extend_from_slice(&10u32.to_le_bytes());
    prefix.extend_from_slice(b"BodiesRoot");
    for entry in scan
        .entries
        .iter()
        .filter(|entry| scan.is_design_stream(entry, ContainerRole::Bulkstream))
    {
        let bytes = scan.entry_bytes(&entry.name)?;
        let Some(start) = bytes
            .windows(prefix.len())
            .position(|window| window == prefix)
        else {
            continue;
        };
        let mut report = |reason: &str| {
            losses.push(
                crate::loss::F3dLossCode::BodyMembersUnreadable
                    .note(format!("{}: BodiesRoot member list {reason}", entry.name)),
            );
        };
        let Some(count_offset) = start.checked_add(prefix.len()) else {
            report("offset overflows");
            continue;
        };
        let mut view = View::over_retained(bytes);
        let Some(count) = view
            .seek(count_offset)
            .and_then(|()| view.u32_le())
            .map(index_from_u32)
            .filter(|&count| count <= 100_000)
            .and_then(|count| bounded_len(u64_from_index(count), 11, view.remaining()))
        else {
            report("has a truncated or out-of-bounds count");
            continue;
        };

        let mut decoded = Vec::new();
        for _ in 0..count {
            let cursor = view.position();
            let Some((entity_suffix, flags)) = body_member(bytes, &mut view) else {
                decoded.clear();
                break;
            };
            let id = design_record_id(&entry.name, ":design-body-member#", u64_from_index(cursor));
            decoded.push(
                DesignBodyMember::try_from(
                    cadmpeg_f3d_native::records::bodies::DesignBodyMemberWire {
                        id,
                        byte_offset: u64_from_index(cursor),
                        entity_suffix,
                        flags,
                    },
                )
                .map_err(CodecError::Malformed)?,
            );
        }
        if decoded.len() == count && bytes.get(view.position()) == Some(&0) {
            out.extend(decoded);
        } else {
            report("entry or closing terminator is malformed");
        }
    }
    Ok(out)
}

/// The entity suffix and the closing word of the member at the position of
/// `view`, which is a local reference with or without an inline type GUID.
fn body_member(bytes: &[u8], view: &mut View<'_>) -> Option<(u64, u16)> {
    let start = view.position();
    if let Some((target, _)) = typed_local_reference(bytes, start) {
        view.seek(start.checked_add(TYPED_LOCAL_REFERENCE_LEN)?)?;
        return Some((u64::from(target), 0));
    }
    (view.u8()? == 1).then_some(())?;
    Some((view.u64_le()?, view.u16_le()?))
}

pub(crate) fn decode_body_bounds(
    scan: &ContainerScan,
    entities: &[DesignEntityHeader],
    given_up: &mut Vec<super::record::GivenUpFrame>,
) -> Result<Vec<DesignBodyBounds>, CodecError> {
    let mut out = Vec::new();
    let offsets = EntityOffsets::of(entities);
    for entity in entities
        .iter()
        .filter(|entity| entity.module() == Some(DESIGN_MODULE_BODY))
    {
        let Some(stream) = native_stream(&entity.id) else {
            continue;
        };
        let Some(entry) = scan.design_stream_entry_for_scope(ContainerRole::Bulkstream, stream)
        else {
            continue;
        };
        let bytes = scan.entry_bytes(&entry.name)?;
        let Some(start) = usize::try_from(entity.byte_offset).ok() else {
            continue;
        };
        let end = offsets
            .next_after(stream, entity.byte_offset)
            .and_then(|offset| usize::try_from(offset).ok())
            .unwrap_or(bytes.len());
        let Ok(record_index) = u32::try_from(entity.entity_id.suffix()) else {
            continue;
        };
        let Some(record_indices) = record_index
            .checked_add(1)
            .zip(record_index.checked_add(2))
            .zip(record_index.checked_add(3))
            .map(|((first, second), third)| [first, second, third])
        else {
            continue;
        };
        let mut record_offsets = [0; 3];
        let mut unique = true;
        for (ordinal, wanted) in record_indices.into_iter().enumerate() {
            let mut matches = indexed_headers_in(bytes, start, end)
                .filter(|(_, record_index)| *record_index == wanted)
                .map(|(offset, _)| offset);
            match (matches.next(), matches.next()) {
                (Some(offset), None) => record_offsets[ordinal] = offset,
                (found, _) => {
                    if found.is_some() {
                        super::record::RecordFrame::new(&entry.name, start, end).give_up(
                            cadmpeg_ir::unknown::part::Cause::Undecoded,
                            format_args!(
                                "Design entity {record_index} has more than one Body bounds record {wanted}"
                            ),
                            given_up,
                        );
                    }
                    unique = false;
                    break;
                }
            }
        }
        if !unique {
            continue;
        }
        let [first, second, third] = record_offsets;
        if !(first < second && second < third) {
            continue;
        }
        let Some(search_at) = third.checked_add(11) else {
            continue;
        };
        let third_end = next_indexed_record_offset(bytes, search_at)
            .filter(|offset| *offset <= end)
            .unwrap_or(end);
        let intervals = [(first, second), (second, third), (third, third_end)];
        let mut repeated = body_bound_candidates(bytes, intervals[0].0, intervals[0].1).filter_map(
            |(marker_offset, values)| {
                let frame = bytes.get(marker_offset..marker_offset.checked_add(49)?)?;
                let mut value_offsets = [marker_offset.checked_add(1)?, 0, 0];
                for (ordinal, (record_start, record_end)) in
                    intervals.iter().copied().enumerate().skip(1)
                {
                    let mut matches = body_bound_candidates(bytes, record_start, record_end)
                        .filter(|(offset, _)| {
                            offset
                                .checked_add(49)
                                .and_then(|end| bytes.get(*offset..end))
                                == Some(frame)
                        })
                        .filter_map(|(offset, _)| offset.checked_add(1));
                    value_offsets[ordinal] = match (matches.next(), matches.next()) {
                        (Some(offset), None) => offset,
                        _ => return None,
                    };
                }
                Some((values, value_offsets))
            },
        );
        let Some((values, value_offsets)) = repeated.next() else {
            continue;
        };
        if repeated.any(|candidate| candidate.0 != values || candidate.1 != value_offsets) {
            super::record::RecordFrame::new(&entry.name, first, third_end).give_up(
                cadmpeg_ir::unknown::part::Cause::Undecoded,
                format_args!("Design entity {record_index} has different Body bounds"),
                given_up,
            );
            continue;
        }
        let Some(record) = super::record::recover_frame(
            body_bounds_record(
                &entry.name,
                entity,
                record_indices,
                [first, second, third],
                values,
                value_offsets,
            ),
            given_up,
            cadmpeg_ir::unknown::part::Cause::Undecoded,
            super::record::RecordFrame::new(&entry.name, first, third_end),
            format_args!(
                "Body bounds for Design entity {}",
                entity.entity_id.suffix()
            ),
        )?
        else {
            continue;
        };
        out.push(record);
    }
    out.sort_by(|a, b| a.id().cmp(b.id()));
    Ok(out)
}

fn body_bounds_record(
    entry_name: &str,
    entity: &DesignEntityHeader,
    record_indices: [u32; 3],
    record_offsets: [usize; 3],
    values: [FiniteReal; 6],
    value_offsets: [usize; 3],
) -> Result<DesignBodyBounds, CodecError> {
    let corner = |start: usize| {
        let [x, y, z] = [
            start,
            start
                .checked_add(1)
                .ok_or_else(|| CodecError::malformed("scene bounds component index overflow"))?,
            start
                .checked_add(2)
                .ok_or_else(|| CodecError::malformed("scene bounds component index overflow"))?,
        ];
        FinitePoint3::new(Point3::new(
            values[x].get() * crate::design::parameters::DESIGN_LENGTH_TO_MILLIMETRE,
            values[y].get() * crate::design::parameters::DESIGN_LENGTH_TO_MILLIMETRE,
            values[z].get() * crate::design::parameters::DESIGN_LENGTH_TO_MILLIMETRE,
        ))
        .ok_or_else(|| {
            CodecError::Malformed("scene bounds maximum and minimum must be finite".into())
        })
    };
    let id = design_record_id(entry_name, ":design-body-bounds#", entity.byte_offset);
    DesignBodyBounds::from_parts(cadmpeg_f3d_native::records::bodies::DesignBodyBoundsWire {
        id,
        entity_suffix: entity.entity_id.suffix(),
        entity_byte_offset: entity.byte_offset,
        record_indices,
        record_byte_offsets: record_offsets.map(u64_from_index),
        value_byte_offsets: value_offsets.map(u64_from_index),
        body_binding_ids: Vec::new(),
        maximum: corner(0)?,
        minimum: corner(3)?,
    })
    .map_err(CodecError::Malformed)
}

fn indexed_headers_in(
    bytes: &[u8],
    mut position: usize,
    end: usize,
) -> impl Iterator<Item = (usize, u32)> + '_ {
    std::iter::from_fn(move || {
        while position.checked_add(11).is_some_and(|next| next <= end) {
            let at = position;
            position = position.checked_add(1)?;
            if View::u32_le_at(bytes, at) != Some(3) {
                continue;
            }
            let Some(class_tag) = bytes.get(at.checked_add(4)?..at.checked_add(7)?) else {
                continue;
            };
            if !class_tag.iter().all(u8::is_ascii_digit) {
                continue;
            }
            let Some(record_index) = View::u32_le_at(bytes, at.checked_add(7)?) else {
                continue;
            };
            return Some((at, record_index));
        }
        None
    })
}

fn body_bound_candidates(
    bytes: &[u8],
    start: usize,
    end: usize,
) -> impl Iterator<Item = (usize, [FiniteReal; 6])> + '_ {
    end.checked_sub(48)
        .into_iter()
        .flat_map(move |last| start..last)
        .filter_map(move |offset| {
            if bytes.get(offset) != Some(&1) {
                return None;
            }
            let values = [
                FiniteReal::new(View::f64_le_at(bytes, offset.checked_add(1)?)?)?,
                FiniteReal::new(View::f64_le_at(bytes, offset.checked_add(9)?)?)?,
                FiniteReal::new(View::f64_le_at(bytes, offset.checked_add(17)?)?)?,
                FiniteReal::new(View::f64_le_at(bytes, offset.checked_add(25)?)?)?,
                FiniteReal::new(View::f64_le_at(bytes, offset.checked_add(33)?)?)?,
                FiniteReal::new(View::f64_le_at(bytes, offset.checked_add(41)?)?)?,
            ];
            let pairs = [
                (values[0], values[3]),
                (values[1], values[4]),
                (values[2], values[5]),
            ];
            (pairs.iter().all(|(max, min)| max >= min) && pairs.iter().any(|(max, min)| max > min))
                .then_some((offset, values))
        })
}

pub(super) fn decode_stream(
    bytes: &[u8],
    stream: &str,
    out: &mut Vec<ConstructionRecipe>,
) -> Result<(), CodecError> {
    let mut counters: FastMap<(ConstructionRecipeKind, Option<&str>), u32> = FastMap::default();
    for &(name, kind) in RECIPES {
        let finder = memchr::memmem::Finder::new(name);
        let mut cursor = 0;
        let mut previous_end = 0;
        while let Some(rel) = bytes.get(cursor..).and_then(|rest| finder.find(rest)) {
            let Some(offset) = cursor.checked_add(rel) else {
                break;
            };
            let Some(next_cursor) = offset.checked_add(1) else {
                break;
            };
            cursor = next_cursor;
            if kind == ConstructionRecipeKind::Face
                && offset
                    .checked_sub(8)
                    .and_then(|start| bytes.get(start..offset))
                    == Some(b"bounded_")
            {
                continue;
            }
            let framed_name = offset
                .checked_sub(4)
                .and_then(|at| View::u32_le_at(bytes, at))
                .and_then(|length| usize::try_from(length).ok())
                == Some(name.len());
            if !framed_name {
                continue;
            }
            let name_end = offset
                .checked_add(name.len())
                .ok_or_else(|| CodecError::malformed("F3D construction recipe offset overflow"))?;
            let parsed_design_id = (kind == ConstructionRecipeKind::Body)
                .then(|| body_recipe_table::last_entry(bytes, previous_end, offset))
                .flatten()
                .or_else(|| prefix_design_id(bytes, offset))
                .or_else(|| {
                    name_end
                        .checked_add(8)
                        .and_then(|at| ascii_id_at(bytes, at))
                });
            let record_index_at = own_reference::offset(bytes, previous_end, offset);
            previous_end = name_end;
            let design = parsed_design_id
                .map(|(value, design_id_at)| -> Result<_, CodecError> {
                    let selector = design_id_at
                        .checked_add(value.len())
                        .and_then(|selector_at| {
                            Some(ConstructionRecipeSelector {
                                value: View::u32_le_at(bytes, selector_at)?,
                                byte_offset: u64::try_from(selector_at).ok()?,
                            })
                        });
                    Ok(
                        cadmpeg_f3d_native::records::recipes::ConstructionRecipeDesign {
                            id: cadmpeg_f3d_native::records::identity::RecordedValue {
                                value: value.to_owned(),
                                offset: u64_from_index(design_id_at),
                            },
                            selector,
                        },
                    )
                })
                .transpose()?;
            let key = (kind, parsed_design_id.map(|(value, _)| value));
            let counter = counters.entry(key).or_default();
            let recipe_index = *counter;
            *counter = counter
                .checked_add(1)
                .ok_or_else(|| CodecError::malformed("F3D construction recipe count overflow"))?;
            let record_index = record_index_at.and_then(|at| {
                Some(cadmpeg_f3d_native::records::identity::RecordedValue {
                    value: View::i32_le_at(bytes, at)?,
                    offset: u64_from_index(at),
                })
            });
            let recipe = ConstructionRecipe {
                id: design_record_id(stream, ":construction-recipe#", u64_from_index(offset)),
                byte_offset: u64_from_index(offset),
                kind,
                design,
                recipe_index,
                record_index,
            };

            out.push(recipe);
        }
    }
    out.sort_by(|left, right| {
        let left_key = {
            let recipe = left;
            {
                recipe.record_index.map(|index| index.value)
            }
        };
        let right_key = {
            let recipe = right;
            {
                recipe.record_index.map(|index| index.value)
            }
        };
        left_key.cmp(&right_key)
    });
    Ok(())
}

/// The Design id whose selector starts 20 bytes before the family name at
/// `offset`.
fn prefix_design_id(bytes: &[u8], offset: usize) -> Option<(&str, usize)> {
    let id_end = offset.checked_sub(20)?;
    for length in 1..=8_usize {
        let Some(length_at) = length
            .checked_add(4)
            .and_then(|span| id_end.checked_sub(span))
        else {
            continue;
        };
        if let Some((id, value_offset)) = ascii_id_at(bytes, length_at) {
            if value_offset.checked_add(id.len()) == Some(id_end) {
                return Some((id, value_offset));
            }
        }
    }
    if let Some(start) = offset.checked_sub(23) {
        let candidate = bytes.get(start..id_end)?;
        if candidate.iter().all(u8::is_ascii_digit) {
            return Some((std::str::from_utf8(candidate).ok()?, start));
        }
    }
    None
}

fn ascii_id_at(bytes: &[u8], length_offset: usize) -> Option<(&str, usize)> {
    let length = usize::try_from(View::u32_le_at(bytes, length_offset)?).ok()?;
    if !(1..=8).contains(&length) {
        return None;
    }
    let start = length_offset.checked_add(4)?;
    let value = bytes.get(start..start.checked_add(length)?)?;
    if !value.iter().all(u8::is_ascii_alphanumeric) {
        return None;
    }
    Some((std::str::from_utf8(value).ok()?, start))
}

#[derive(Clone)]
pub(crate) struct BodyBinding {
    pub(crate) asm_key: u64,
    pub(crate) asm_key_offset: usize,
    entity_suffix_offset: usize,
    pub(crate) entity_suffix: u64,
}

impl BodyBinding {
    pub(crate) fn entity_suffix_offset(&self) -> usize {
        self.entity_suffix_offset
    }
}

#[derive(Clone)]
struct BodyMapRecord {
    blob_name: String,
    blob_name_offset: usize,
    container: Option<u64>,
    bindings: Vec<BodyBinding>,
}

#[derive(Clone, Copy)]
enum ReferencePadding {
    None,
    TwoZeros,
}

impl ReferencePadding {
    fn snapshot_reserved(self) -> usize {
        match self {
            Self::None => 2,
            Self::TwoZeros => 0,
        }
    }

    fn container_reserved(self) -> usize {
        match self {
            Self::None => 3,
            Self::TwoZeros => 1,
        }
    }
}

struct LocalReferenceCandidate {
    target: u64,
    end: usize,
    inline_type_guid: Option<String>,
    padding: ReferencePadding,
}

fn local_reference_candidates(
    bytes: &[u8],
    at: usize,
    allow_extra_zero: bool,
) -> Vec<LocalReferenceCandidate> {
    let mut candidates = Vec::new();
    let mut end = at;
    if let Some(reference) = take_reference(bytes, &mut end) {
        if let Some((target, inline_type_guid)) = reference.into_local() {
            candidates.push(LocalReferenceCandidate {
                target,
                end,
                inline_type_guid: inline_type_guid.map(std::borrow::ToOwned::to_owned),
                padding: ReferencePadding::TwoZeros,
            });
            if allow_extra_zero && bytes.get(end) == Some(&0) {
                if let Some(padded_end) = end.checked_add(1) {
                    candidates.push(LocalReferenceCandidate {
                        target,
                        end: padded_end,
                        inline_type_guid: inline_type_guid.map(std::borrow::ToOwned::to_owned),
                        padding: ReferencePadding::TwoZeros,
                    });
                }
            }
        }
    }
    if at.checked_add(2).and_then(|end| bytes.get(at..end)) == Some(&[1, 1]) {
        if let (Some(target_at), Some(end)) = (at.checked_add(2), at.checked_add(10)) {
            if let Some(target) = View::u64_le_at(bytes, target_at) {
                candidates.push(LocalReferenceCandidate {
                    target,
                    end,
                    inline_type_guid: None,
                    padding: ReferencePadding::None,
                });
                if allow_extra_zero && bytes.get(end) == Some(&0) {
                    if let Some(padded_end) = end.checked_add(1) {
                        candidates.push(LocalReferenceCandidate {
                            target,
                            end: padded_end,
                            inline_type_guid: None,
                            padding: ReferencePadding::None,
                        });
                    }
                }
            }
        }
    }
    candidates
}

fn reference_has_type(
    meta: &crate::metastream::MetaStream,
    reference: &LocalReferenceCandidate,
    expected_type_guid: &str,
) -> bool {
    reference
        .inline_type_guid
        .as_deref()
        .is_none_or(|guid| guid.eq_ignore_ascii_case(expected_type_guid))
        && crate::metastream::registered_as(&meta.types, reference.target, expected_type_guid)
}

/// The registration of one body-map carrier family, and the start of its frame.
struct CarrierForm {
    kind: &'static str,
    type_guid: &'static str,
    versions: &'static [u32],
    header: fn(&[u8], u64) -> bool,
}

const MODERN_CARRIER: CarrierForm = CarrierForm {
    kind: "body-map carrier",
    type_guid: crate::design::body::BODY_MAP_CARRIER_TYPE_GUID,
    versions: &[crate::design::body::BODY_MAP_CARRIER_TYPE_VERSION],
    header: |record, entity| {
        View::u32_le_at(record, indexed_design_record_header::RECORD_INDEX).map(u64::from)
            == Some(entity)
    },
};

const SNAPSHOT_CARRIER: CarrierForm = CarrierForm {
    kind: "snapshot body-map carrier",
    type_guid: crate::design::body::SNAPSHOT_BODY_MAP_CARRIER_TYPE_GUID,
    versions: &crate::design::body::SNAPSHOT_BODY_MAP_CARRIER_TYPE_VERSIONS,
    header: |record, entity| {
        View::u64_le_at(record, snapshot_prefix::ENTITY_ID) == Some(entity)
            && record.get(snapshot_prefix::RESERVED_ZERO_RUN..snapshot_prefix::COMPANION_REFERENCE)
                == Some(snapshot_prefix::RESERVED_ZERO_RUN_VALUE.as_slice())
    },
};

/// The body maps of the `form` carriers that a stream registers. One loss
/// names the carriers that do not read.
fn carrier_maps(
    bytes: &[u8],
    meta: &crate::metastream::MetaStream,
    form: &CarrierForm,
    losses: &mut Vec<LossNote>,
    parse: impl Fn(usize, usize, u64) -> Result<Option<BodyMapRecord>, CodecError>,
) -> Result<Vec<BodyMapRecord>, CodecError> {
    let rows = meta
        .types
        .iter()
        .enumerate()
        .filter(|(_, row)| row.is_type(form.type_guid))
        .collect::<Vec<_>>();
    if rows.is_empty() {
        return Ok(Vec::new());
    }
    let index = super::record::recover_partial(
        crate::metastream::primary_record_frames(meta, bytes.len()),
        losses,
        F3dLossCode::BodyMapUnread,
        format_args!("the {} records", form.kind),
    )?;
    let Some(index) = index else {
        return Ok(Vec::new());
    };
    let mut frames = FastMap::with_capacity_and_hasher(
        index.len(),
        cadmpeg_ir::identity_hash::FastBuildHasher::default(),
    );
    for frame in index {
        cadmpeg_core::decode::insert_unique(&mut frames, frame.entity_id, frame);
    }
    let mut registered = FastSet::default();
    let carriers = rows.into_iter().flat_map(|(ordinal, row)| {
        row.entities
            .values()
            .map(move |entity| (*entity, (ordinal, row, *entity)))
    });
    super::record::recover_each(
        carriers,
        losses,
        F3dLossCode::BodyMapUnread,
        form.kind,
        |(ordinal, row, entity)| {
            if !form.versions.contains(&row.version) {
                return Err(CodecError::NotImplemented(format!(
                    "unsupported F3D Design {} version {}",
                    form.kind, row.version
                )));
            }
            let framed = frames.get(&entity).copied().flatten().filter(|frame| {
                let record = &bytes[frame.start..frame.end];
                View::u32_le_at(record, 0) == Some(3)
                    && cadmpeg_f3d_native::records::references::row_tag(ordinal).is_some_and(
                        |tag| {
                            record.get(
                                indexed_design_record_header::CLASS_TAG
                                    ..indexed_design_record_header::RECORD_INDEX,
                            ) == Some(tag.as_bytes())
                        },
                    )
                    && (form.header)(record, entity)
            });
            match framed {
                Some(frame)
                    if row.module == DESIGN_MODULE_BODY
                        && row.has_base(crate::design::body::BODY_MAP_CARRIER_BASE_TYPE_GUID)
                        && registered.insert(entity) =>
                {
                    parse(frame.start, frame.end, entity)?
                        .map(Some)
                        .ok_or_else(|| {
                            CodecError::NotImplemented(format!(
                                "F3D Design {} entity {entity} has an unknown layout",
                                form.kind
                            ))
                        })
                }
                _ => Err(crate::design::text::malformed_design(format_args!(
                    "F3D Design {} entity {entity} has no one registered primary record",
                    form.kind
                ))),
            }
        },
    )
}

fn snapshot_body_map_records(
    bytes: &[u8],
    meta: &crate::metastream::MetaStream,
    losses: &mut Vec<LossNote>,
) -> Result<Vec<BodyMapRecord>, CodecError> {
    carrier_maps(
        bytes,
        meta,
        &SNAPSHOT_CARRIER,
        losses,
        |start, end, entity| parse_snapshot_body_map_frame(bytes, meta, start, end, entity),
    )
}

fn parse_snapshot_body_map_frame(
    bytes: &[u8],
    meta: &crate::metastream::MetaStream,
    start: usize,
    end: usize,
    entity: u64,
) -> Result<Option<BodyMapRecord>, CodecError> {
    let Some(companion_entity) = entity.checked_add(1) else {
        return Ok(None);
    };
    let Some(companion_at) = start.checked_add(snapshot_prefix::COMPANION_REFERENCE) else {
        return Ok(None);
    };
    let mut invalid_name = false;
    for companion in local_reference_candidates(bytes, companion_at, true) {
        let reserved_count = companion.padding.snapshot_reserved();
        let Some(reserved_end) = companion.end.checked_add(reserved_count) else {
            continue;
        };
        if companion.target != companion_entity
            || !reference_has_type(
                meta,
                &companion,
                crate::design::body::SNAPSHOT_BODY_LIST_TYPE_GUID,
            )
            || !zeros_in(bytes, companion.end..reserved_end)
        {
            continue;
        }
        let count_at = reserved_end;
        let Some(pair_count) = View::u32_le_at(bytes, count_at) else {
            continue;
        };
        let count = usize::try_from(pair_count)
            .map_err(|_| CodecError::malformed("F3D snapshot body-map count exceeds usize"))?;
        let Some(pairs_start) = count_at.checked_add(4) else {
            continue;
        };
        let Some(pairs_end) = count
            .checked_mul(16)
            .and_then(|span| pairs_start.checked_add(span))
        else {
            continue;
        };
        let Some(pairs) = bytes.get(pairs_start..pairs_end) else {
            continue;
        };
        if pairs.chunks_exact(16).any(|pair| {
            View::u64_le_at(pair, 8).is_none_or(|body_entity| {
                !crate::metastream::registered_as(
                    &meta.types,
                    body_entity,
                    cadmpeg_f3d_native::records::presentation::BODY_PRESENTATION_TYPE_GUID,
                )
            })
        }) {
            continue;
        }
        for container in local_reference_candidates(bytes, pairs_end, false) {
            let reserved_count = container.padding.container_reserved();
            let Some(reserved_end) = container.end.checked_add(reserved_count) else {
                continue;
            };
            if !reference_has_type(
                meta,
                &container,
                cadmpeg_f3d_native::records::presentation::BREP_CONTAINER_TYPE_GUID,
            ) || !bytes
                .get(container.end..reserved_end)
                .is_some_and(|reserved| {
                    reserved
                        .iter()
                        .all(|byte| *byte == snapshot_tail::RESERVED_ZERO_VALUE)
                })
            {
                continue;
            }
            let name_at = reserved_end;
            let Some(max_chars) = name_at
                .checked_add(4)
                .and_then(|payload| end.checked_sub(payload))
                .and_then(|remaining| remaining.checked_div(2))
            else {
                invalid_name = true;
                continue;
            };
            let Some((blob_name, name_end)) = lp_utf16_bounded(bytes, name_at, 0..=max_chars)
            else {
                invalid_name = true;
                continue;
            };
            if name_end != end
                || (!blob_name.is_empty()
                    && (!is_brep_blob_basename(&blob_name)
                        || std::path::Path::new(&blob_name).extension()
                            != Some(std::ffi::OsStr::new("smb"))))
                || (blob_name.is_empty() && pair_count != 0)
            {
                continue;
            }
            let mut bindings = Vec::new();

            for (ordinal, pair) in pairs.chunks_exact(16).enumerate() {
                let mut pair = View::over_retained(pair);
                let asm_key_offset = ordinal
                    .checked_mul(16)
                    .and_then(|delta| pairs_start.checked_add(delta))
                    .ok_or_else(|| {
                        CodecError::malformed("F3D snapshot body-map offset overflow")
                    })?;
                let entity_suffix_offset = asm_key_offset.checked_add(8).ok_or_else(|| {
                    CodecError::malformed("F3D snapshot body-map suffix offset overflow")
                })?;
                bindings.push(BodyBinding {
                    asm_key: pair.req_u64_le()?,
                    asm_key_offset,
                    entity_suffix_offset,
                    entity_suffix: pair.req_u64_le()?,
                });
            }
            let blob_name_offset = name_at.checked_add(4).ok_or_else(|| {
                CodecError::malformed("F3D snapshot body-map name offset overflow")
            })?;
            return Ok(Some(BodyMapRecord {
                blob_name,
                blob_name_offset,
                container: None,
                bindings,
            }));
        }
    }
    if invalid_name {
        return Err(CodecError::malformed(
            "F3D snapshot body-map basename has invalid framing",
        ));
    }
    Ok(None)
}

struct BodyMapCarriers {
    maps: Vec<BodyMapRecord>,
    zero_pair_named: Vec<BodyMapRecord>,
}

fn body_map_carriers(
    bytes: &[u8],
    meta: &crate::metastream::MetaStream,
    losses: &mut Vec<LossNote>,
) -> Result<BodyMapCarriers, CodecError> {
    let records = carrier_maps(
        bytes,
        meta,
        &MODERN_CARRIER,
        losses,
        |start, end, entity| {
            let mut matched = None;
            for prefix_len in crate::design::body::BODY_MAP_ZERO_PREFIX_LENGTHS {
                let Some(record) = parse_body_map_frame(bytes, meta, start, end, prefix_len)?
                else {
                    continue;
                };
                if matched.replace(record).is_some() {
                    return Err(crate::design::text::malformed_design(format_args!(
                        "F3D Design body-map carrier entity {entity} has an ambiguous frame"
                    )));
                }
            }
            Ok(matched)
        },
    )?;
    let (zero_pair_named, maps) = records
        .into_iter()
        .partition(|record| record.bindings.is_empty() && !record.blob_name.is_empty());
    Ok(BodyMapCarriers {
        maps,
        zero_pair_named,
    })
}

pub(super) fn container_blobs(
    bytes: &[u8],
    meta: &crate::metastream::MetaStream,
) -> Result<Vec<(u64, String)>, CodecError> {
    let BodyMapCarriers {
        maps,
        zero_pair_named,
    } = body_map_carriers(bytes, meta, &mut Vec::new())?;
    Ok(maps
        .into_iter()
        .chain(zero_pair_named)
        .filter(|record| !record.blob_name.is_empty())
        .filter_map(|record| Some((record.container?, record.blob_name)))
        .collect())
}

pub(crate) fn body_bindings(
    bytes: &[u8],
    meta: &crate::metastream::MetaStream,
) -> Result<Vec<BodyBinding>, CodecError> {
    Ok(selected_body_map_records(bytes, meta)?
        .into_iter()
        .flat_map(|record| record.bindings)
        .collect())
}

pub(super) fn mapped_entities(
    bytes: &[u8],
    meta: &crate::metastream::MetaStream,
) -> Result<HashSet<u64>, CodecError> {
    Ok(selected_body_map_records(bytes, meta)?
        .iter()
        .flat_map(|record| &record.bindings)
        .map(|binding| binding.entity_suffix)
        .collect())
}

impl BodyMapRecord {
    fn selects_nothing(&self) -> bool {
        self.bindings.is_empty() && self.blob_name.is_empty()
    }
}

fn selected_body_map_records(
    bytes: &[u8],
    meta: &crate::metastream::MetaStream,
) -> Result<Vec<BodyMapRecord>, CodecError> {
    let mut losses = Vec::new();
    let modern = body_map_carriers(bytes, meta, &mut losses)?.maps;
    if !losses.is_empty() || modern.iter().any(|record| !record.selects_nothing()) {
        return Ok(modern);
    }
    let snapshots = snapshot_body_map_records(bytes, meta, &mut losses)?;
    Ok(choose_body_maps(bytes, meta, modern, snapshots)?.0)
}

fn choose_body_maps(
    bytes: &[u8],
    meta: &crate::metastream::MetaStream,
    modern: Vec<BodyMapRecord>,
    snapshots: Vec<BodyMapRecord>,
) -> Result<(Vec<BodyMapRecord>, bool), CodecError> {
    if modern.is_empty() {
        return Ok((snapshots, false));
    }
    if modern.iter().all(BodyMapRecord::selects_nothing)
        && snapshots.iter().any(|record| !record.bindings.is_empty())
        && pairs_are_flagged(
            &snapshots,
            &super::scopes::base_feature::flagged_base_feature_body_entities(bytes, meta)?,
        )
    {
        return Ok((snapshots, true));
    }
    Ok((modern, false))
}

fn pairs_are_flagged(snapshots: &[BodyMapRecord], flagged: &HashSet<u64>) -> bool {
    snapshots
        .iter()
        .flat_map(|record| &record.bindings)
        .all(|binding| flagged.contains(&binding.entity_suffix))
}

/// The loss of the model bodies that `edited`, the snapshot records of
/// `stream` that a flagged Base Feature selects, name.
fn flagged_selection_loss(stream: &str, edited: Option<&[BodyMapRecord]>) -> Option<LossNote> {
    let entities = edited?
        .iter()
        .flat_map(|record| &record.bindings)
        .map(|binding| binding.entity_suffix.to_string())
        .collect::<Vec<_>>();
    Some(
        F3dLossCode::FlaggedBaseFeatureBodySelected.note(format!(
            "Design stream `{stream}` has only empty modern body maps and a `Base Feature` result-body frame with flag byte 1; its snapshot body maps select the model bodies: body entities {}.",
            entities.join(", ")
        )),
    )
}

pub(crate) struct ModelBodySelection {
    pub(crate) body_count: Option<usize>,
    pub(crate) blob_names: Vec<String>,
    pub(crate) explicitly_empty: bool,
    pub(crate) losses: Vec<LossNote>,
}

struct SelectedStream<'a> {
    name: &'a str,
    bytes: &'a [u8],
    metadata: std::sync::Arc<crate::metastream::MetaStream>,
    maps: Vec<BodyMapRecord>,
}

pub(crate) fn design_model_selection_and_bindings(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    scan: &ContainerScan,
) -> Result<(ModelBodySelection, Vec<DesignBodyBinding>), CodecError> {
    let (mut selection, streams) = select_model_streams(scan)?;
    let bindings = bind_streams(
        ctx,
        scan,
        streams,
        &mut selection.losses,
        BodySelectors {
            active_basename: None,
            body_keys: &[],
            ordinal_blobs: &std::collections::BTreeSet::new(),
        },
    )?;
    Ok((selection, bindings))
}

pub(crate) fn design_model_selection(
    scan: &ContainerScan,
) -> Result<ModelBodySelection, CodecError> {
    Ok(select_model_streams(scan)?.0)
}

fn select_model_streams<'a>(
    scan: &'a ContainerScan,
) -> Result<(ModelBodySelection, Vec<SelectedStream<'a>>), CodecError> {
    let mut losses = Vec::new();
    let mut unmatched = |finding: std::fmt::Arguments<'_>| {
        losses.push(F3dLossCode::BodyMapBlobUnmatched.note(finding.to_string()));
    };
    let mut archived = std::collections::BTreeSet::<&str>::new();
    for entry in scan.entries.iter().filter(|entry| {
        scan.belongs_to_design_asset(&entry.name)
            && matches!(entry.role, ContainerRole::BrepSmb | ContainerRole::BrepSmbh)
    }) {
        let basename = entry.name.rsplit('/').next().unwrap_or(&entry.name);
        if !archived.insert(basename) {
            unmatched(format_args!(
                "two BREP entries have the basename {basename}; the first one stands."
            ));
        }
    }
    let mut unread = Vec::new();
    let mut classified = HashSet::<String>::new();
    let mut saw_modern_map = false;
    let mut states_maps = false;
    let mut flagged_losses = Vec::new();
    let mut streams = Vec::new();
    let mut inventory_complete = true;
    for entry in scan
        .entries
        .iter()
        .filter(|entry| scan.is_design_stream(entry, ContainerRole::Bulkstream))
    {
        let bytes = scan.entry_bytes(&entry.name)?;
        let Some(metadata) =
            crate::design::decode::meta::metadata_for_bulk_stream(scan, &entry.name)?
        else {
            inventory_complete = false;
            continue;
        };
        let known_unread = unread.len();
        let BodyMapCarriers {
            maps: modern,
            zero_pair_named,
        } = body_map_carriers(bytes, &metadata, &mut unread)?;
        let modern_read = unread.len() == known_unread;
        let mut snapshots = snapshot_body_map_records(bytes, &metadata, &mut unread)?;
        saw_modern_map |= !modern.is_empty();
        states_maps |= !modern.is_empty() || !snapshots.is_empty();
        snapshots.retain(|record| {
            !record.bindings.is_empty()
                || record.blob_name.is_empty()
                || archived.contains(record.blob_name.as_str())
        });
        classified.extend(
            zero_pair_named
                .iter()
                .chain(&modern)
                .chain(&snapshots)
                .map(|record| record.blob_name.clone()),
        );
        let (maps, flagged) = if modern_read {
            choose_body_maps(bytes, &metadata, modern, snapshots)?
        } else {
            (modern, false)
        };
        flagged_losses.extend(flagged_selection_loss(
            &entry.name,
            flagged.then_some(maps.as_slice()),
        ));
        streams.push(SelectedStream {
            name: &entry.name,
            bytes,
            metadata,
            maps,
        });
    }
    let maps_read = unread.is_empty();

    let mut selected = std::collections::BTreeSet::<String>::new();
    for stream in &mut streams {
        stream.maps.retain(|record| {
            let name = &record.blob_name;
            if name.is_empty() {
                return true;
            }
            let first = selected.insert(name.clone());
            if !first {
                unmatched(format_args!(
                    "two body maps name BREP entry {name:?}; the first one stands."
                ));
            } else if !archived.contains(name.as_str()) {
                unmatched(format_args!(
                    "a body map names BREP entry {name:?}, which the archive does not store."
                ));
            }
            first
        });
    }
    let bodies = || streams.iter().flat_map(|stream| &stream.maps);
    let explicitly_empty =
        maps_read && saw_modern_map && bodies().all(BodyMapRecord::selects_nothing);
    let body_count = (states_maps && maps_read && inventory_complete)
        .then(|| bodies().map(|record| record.bindings.len()).sum());
    selected.retain(|name| archived.contains(name.as_str()));
    for name in archived {
        let unnamed = !classified.contains(name);
        if !states_maps || (unnamed && !maps_read) {
            selected.insert(name.to_owned());
        } else if unnamed {
            unmatched(format_args!(
                "no body map classifies BREP entry {name:?}; its bodies are left out."
            ));
        }
    }
    losses.append(&mut unread);
    losses.append(&mut flagged_losses);
    let selection = ModelBodySelection {
        blob_names: selected.into_iter().collect(),
        body_count,
        explicitly_empty,
        losses,
    };
    Ok((selection, streams))
}

fn parse_body_map_frame(
    bytes: &[u8],
    meta: &crate::metastream::MetaStream,
    start: usize,
    end: usize,
    prefix_len: usize,
) -> Result<Option<BodyMapRecord>, CodecError> {
    let Some(count_at) = start
        .checked_add(indexed_design_record_header::LEN)
        .and_then(|payload| payload.checked_add(prefix_len))
    else {
        return Ok(None);
    };
    let Some(header_end) = start.checked_add(indexed_design_record_header::LEN) else {
        return Ok(None);
    };
    if !zeros_in(bytes, header_end..count_at) {
        return Ok(None);
    }
    let Some(pair_count) = View::u32_le_at(bytes, count_at) else {
        return Ok(None);
    };
    let count = usize::try_from(pair_count).map_err(|_| {
        crate::design::text::malformed_design(format_args!(
            "F3D Design body map at byte {start} pair count does not fit this platform"
        ))
    })?;
    let Some(pairs_start) = count_at.checked_add(4) else {
        return Ok(None);
    };
    let Some(pairs_end) = count
        .checked_mul(16)
        .and_then(|span| pairs_start.checked_add(span))
    else {
        return Ok(None);
    };
    let decode_name = |name_at: usize| -> Result<Option<(usize, String)>, CodecError> {
        let Some(max_name_chars) = name_at
            .checked_add(4)
            .and_then(|payload| end.checked_sub(payload))
            .and_then(|remaining| remaining.checked_div(2))
        else {
            return Ok(None);
        };
        let Some((blob_name, name_end)) = lp_utf16_bounded(bytes, name_at, 0..=max_name_chars)
        else {
            return Ok(None);
        };
        Ok((name_end == end
            && ((pair_count == 0 && blob_name.is_empty())
                || (is_brep_blob_basename(&blob_name)
                    && std::path::Path::new(&blob_name).extension()
                        == Some(std::ffi::OsStr::new("smbh")))))
        .then_some((name_at, blob_name)))
    };
    let mut typed_name = None;
    for reference in local_reference_candidates(bytes, pairs_end, true) {
        if !reference_has_type(
            meta,
            &reference,
            cadmpeg_f3d_native::records::presentation::BREP_CONTAINER_TYPE_GUID,
        ) {
            continue;
        }
        if let Some(name) = decode_name(reference.end)? {
            if typed_name.replace((name, reference.target)).is_some() {
                return Err(CodecError::malformed(
                    "F3D Design body-map frame has ambiguous typed reference tails",
                ));
            }
        }
    }
    let fixed_name = if typed_name.is_none()
        && View::u64_le_at(bytes, pairs_end).is_some()
        && pairs_end
            .checked_add(8)
            .and_then(|at| View::u32_le_at(bytes, at))
            == Some(0)
    {
        match pairs_end.checked_add(12) {
            Some(name_at) => decode_name(name_at)?,
            None => None,
        }
    } else {
        None
    };
    let container = typed_name.as_ref().map(|(_, target)| *target);
    let Some((name_at, blob_name)) = typed_name.map(|(name, _)| name).or(fixed_name) else {
        return Ok(None);
    };

    let mut bindings = Vec::new();

    for pair in 0..count {
        let Some(at) = pair
            .checked_mul(16)
            .and_then(|delta| pairs_start.checked_add(delta))
        else {
            return Err(crate::design::text::malformed_design(format_args!(
                "F3D Design body map at byte {start} pair offset overflow"
            )));
        };
        let Some(suffix_at) = at.checked_add(8) else {
            return Err(crate::design::text::malformed_design(format_args!(
                "F3D Design body map at byte {start} suffix offset overflow"
            )));
        };
        let (Some(key), Some(suffix)) = (
            View::u64_le_at(bytes, at),
            View::u64_le_at(bytes, suffix_at),
        ) else {
            return Err(crate::design::text::malformed_design(format_args!(
                "F3D Design body map at byte {start} has a truncated pair run"
            )));
        };
        bindings.push(BodyBinding {
            asm_key: key,
            asm_key_offset: at,
            entity_suffix_offset: suffix_at,
            entity_suffix: suffix,
        });
    }
    let blob_name_offset = name_at.checked_add(4).ok_or_else(|| {
        crate::design::text::malformed_design(format_args!(
            "F3D Design body map at byte {start} name offset overflow"
        ))
    })?;
    Ok(Some(BodyMapRecord {
        blob_name,
        blob_name_offset,
        container,
        bindings,
    }))
}

fn is_brep_blob_basename(value: &str) -> bool {
    let extension = value.rsplit_once('.').map(|(_, extension)| extension);
    value.starts_with("BREP.")
        && matches!(extension, Some("smb" | "smbh"))
        && !value.contains(['/', '\\'])
}

pub(crate) fn decode_design_body_bindings(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    scan: &ContainerScan,
    active_brep_entry: Option<&str>,
    body_keys: &[BodyNativeKey],
    ordinal_blobs: &std::collections::BTreeSet<String>,
) -> Result<Vec<DesignBodyBinding>, CodecError> {
    bind_streams(
        ctx,
        scan,
        select_model_streams(scan)?.1,
        &mut Vec::new(),
        BodySelectors {
            active_basename: active_brep_entry.and_then(|entry| entry.rsplit('/').next()),
            body_keys,
            ordinal_blobs,
        },
    )
}

#[derive(Clone, Copy)]
struct BodySelectors<'a> {
    active_basename: Option<&'a str>,
    body_keys: &'a [BodyNativeKey],
    ordinal_blobs: &'a std::collections::BTreeSet<String>,
}

fn bind_streams(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    scan: &ContainerScan,
    streams: Vec<SelectedStream<'_>>,
    losses: &mut Vec<LossNote>,
    selectors: BodySelectors<'_>,
) -> Result<Vec<DesignBodyBinding>, CodecError> {
    let components = super::meta::decode_component_naming_spaces(scan)
        .and_then(|naming| super::components::decode_local_components(scan, &naming.spaces));
    let components = super::record::recover_partial(
        components,
        losses,
        F3dLossCode::BodyOwnersUnread,
        "the local component definitions of the bodies",
    )?
    .unwrap_or_default();
    let mut out = Vec::new();
    for SelectedStream {
        name,
        bytes,
        metadata,
        maps,
    } in streams
    {
        let memberships = super::record::recover_partial(
            super::component_bodies::owners_from_scan(ctx, scan, name, bytes, &metadata),
            losses,
            F3dLossCode::BodyOwnersUnread,
            format_args!("the component owners of the bodies of Design stream `{name}`"),
        )?;
        let Some(memberships) = memberships else {
            continue;
        };
        let frames = super::meta::scan_design_primary_frames(scan, name, &metadata);
        let mapped = maps
            .iter()
            .flat_map(|record| &record.bindings)
            .map(|binding| binding.entity_suffix)
            .collect();
        let hidden_by_entity =
            browser_node_visibility(name, bytes, &metadata, frames, &mapped, losses)?;
        let consumed = scan.entry_view(name).map_or(Ok(HashMap::new()), |root| {
            super::body_consumers::consumed_body_entities(root, &metadata, |entity| {
                memberships.owners.contains_key(&entity)
            })
        });
        let consumed = super::record::recover_partial(
            consumed,
            losses,
            F3dLossCode::BodyOwnersUnread,
            format_args!("the features that consume the bodies of Design stream `{name}`"),
        )?
        .unwrap_or_default();
        push_body_map_bindings(
            BindingInputs {
                stream_name: name,
                selectors,
                components: &components,
                memberships: &memberships,
                hidden_by_entity: &hidden_by_entity,
                consumed: &consumed,
            },
            maps,
            &mut out,
        )?;
    }
    super::component_bodies::release_contested_roster_owners(&mut out);
    out.sort_by(|a, b| a.id().cmp(b.id()));
    Ok(out)
}

#[derive(Clone, Copy)]
struct BindingInputs<'a> {
    stream_name: &'a str,
    selectors: BodySelectors<'a>,
    components: &'a std::collections::BTreeMap<String, super::components::StreamComponents>,
    memberships: &'a super::component_bodies::BodyMemberships,
    hidden_by_entity: &'a HashMap<u64, BrowserNodeVisibility>,
    consumed: &'a HashMap<u64, std::collections::BTreeSet<u64>>,
}

fn push_body_map_bindings(
    inputs: BindingInputs<'_>,
    records: Vec<BodyMapRecord>,
    out: &mut Vec<DesignBodyBinding>,
) -> Result<(), CodecError> {
    let BindingInputs {
        stream_name,
        selectors:
            BodySelectors {
                active_basename,
                body_keys,
                ordinal_blobs,
            },
        components,
        memberships,
        hidden_by_entity,
        consumed,
    } = inputs;
    for record in records {
        let selector_ordinal = ordinal_blobs.contains(&record.blob_name);
        let pair_count = u32::try_from(record.bindings.len())
            .map_err(|_| CodecError::malformed("F3D Design body map exceeds u32::MAX pairs"))?;
        let mut source_bodies = Vec::new();
        if pair_count != 0 {
            for key in body_keys.iter().filter(|key| {
                key.source_brep.as_deref().map_or_else(
                    || active_basename == Some(record.blob_name.as_str()),
                    |source| source == record.blob_name,
                )
            }) {
                source_bodies.push(key);
            }
        }
        let mut pairs = Vec::new();
        let mut lowest = HashMap::new();
        for (ordinal, binding) in (0..pair_count).zip(&record.bindings) {
            let owner = memberships.owners.get(&binding.entity_suffix);
            let cluster_owner = components
                .get(&cadmpeg_f3d_native::ids::native_scope(stream_name))
                .and_then(|components| components.cluster_owner(binding.entity_suffix));
            let hidden = hidden_by_entity
                .get(&binding.entity_suffix)
                .is_some_and(|node| node.hidden);
            let consumers = consumed.get(&binding.entity_suffix);
            let history_only = owner.is_none()
                && memberships
                    .lists
                    .omit(consumers.is_some(), hidden && cluster_owner.is_none());
            let effective_owner = match owner {
                Some(owner) => Some(owner),
                None if !history_only => memberships.back_owners.get(&binding.entity_suffix),
                None => None,
            };
            let body = if history_only {
                None
            } else {
                crate::brep::resolve_map_selector(
                    source_bodies.iter().copied(),
                    binding.asm_key,
                    selector_ordinal,
                )
                .map(|found| found.value)
            };
            if let Some(body) = body {
                let first = lowest.entry(body.clone()).or_insert(binding.asm_key);
                *first = binding.asm_key.min(*first);
            }
            let id = design_record_id(
                stream_name,
                ":design-body-binding#",
                u64_from_index(binding.asm_key_offset),
            );
            pairs.push(cadmpeg_f3d_native::records::bodies::DesignBodyBindingWire {
                id,
                stream: stream_name.to_owned(),
                pair_count,
                pair_ordinal: ordinal,
                asm_body_key: binding.asm_key,
                asm_body_key_offset: u64_from_index(binding.asm_key_offset),
                entity_suffix: binding.entity_suffix,
                entity_suffix_offset: u64_from_index(binding.entity_suffix_offset()),
                blob_name: record.blob_name.clone(),
                blob_name_offset: u64_from_index(record.blob_name_offset),
                body: body.cloned(),
                component_owner: effective_owner
                    .and_then(super::component_bodies::OwnerResolution::admitted)
                    .cloned(),
                component_owner_unresolved: effective_owner
                    .is_some_and(|owner| owner.admitted().is_none()),
                history_only,
                selector_ordinal,
                consumers: consumers
                    .filter(|_| history_only)
                    .map(|consumers| consumers.iter().copied().collect())
                    .unwrap_or_default(),
            });
        }
        for mut pair in pairs {
            // A body that two selectors name belongs to the lower one.
            pair.body
                .take_if(|body| lowest.get(body) != Some(&pair.asm_body_key));
            out.push(DesignBodyBinding::try_from(pair).map_err(CodecError::Malformed)?);
        }
    }
    Ok(())
}

pub(crate) fn bind_body_bounds(
    bounds: &mut [DesignBodyBounds],
    bindings: &[DesignBodyBinding],
) -> Result<(), CodecError> {
    for bounds in bounds {
        let Some(stream) = native_stream(bounds.id()) else {
            continue;
        };
        let mut matches = Vec::new();
        for binding in bindings {
            if binding.entity_suffix != bounds.entity_suffix()
                || stream != cadmpeg_f3d_native::ids::native_scope(binding.stream())
            {
                continue;
            }
            matches.push(binding);
        }
        matches.sort_by_key(|binding| binding.asm_body_key_offset());
        let mut ids = Vec::new();
        for binding in matches {
            ids.push(
                cadmpeg_f3d_native::records::bodies::DesignBodyBindingId::try_from(
                    binding.id().to_owned(),
                )
                .map_err(CodecError::Malformed)?,
            );
        }
        bounds.set_body_binding_ids(ids);
    }
    Ok(())
}

/// Decode per-body display visibility from the Design `BulkStream`.
///
/// Each BREP body-map record resolves blob-qualified body selectors to Design
/// entity suffixes, and each entity's browser-node record carries a hidden flag
/// directly after the node GUID
/// ([spec §3.1](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/f3d.md#31-design-metadata)).
/// The result maps each blob and body selector to its display visibility;
/// bodies without records are absent.
#[derive(Debug, Clone)]
pub(crate) struct DecodedBodyVisibility {
    pub(crate) stream: String,
    pub(crate) byte_offset: u64,
    pub(crate) asm_body_key_offset: u64,
    pub(crate) entity_suffix: u64,
    pub(crate) browser_node_entity: u64,
    pub(crate) visible: bool,
    pub(crate) display: Option<BodyDisplay>,
}

const BODY_DISPLAY_FIRST_VERSION: u32 = 13;

const BODY_DISPLAY_UNSET_RUN: [u8; 32] = {
    let u = (-1.0_f64).to_le_bytes();
    [
        u[0], u[1], u[2], u[3], u[4], u[5], u[6], u[7], u[0], u[1], u[2], u[3], u[4], u[5], u[6],
        u[7], u[0], u[1], u[2], u[3], u[4], u[5], u[6], u[7], u[0], u[1], u[2], u[3], u[4], u[5],
        u[6], u[7],
    ]
};

static BODY_DISPLAY_UNSET_FINDER: std::sync::LazyLock<memchr::memmem::Finder<'static>> =
    std::sync::LazyLock::new(|| memchr::memmem::Finder::new(&BODY_DISPLAY_UNSET_RUN));

fn body_display(
    bytes: &[u8],
    start: usize,
    end: usize,
    record_version: u32,
) -> Option<BodyDisplay> {
    let record = bytes.get(start..end)?;
    let mut runs = BODY_DISPLAY_UNSET_FINDER.find_iter(record);
    let at = runs.next()?;
    if runs.next().is_some() {
        return None;
    }
    let flag_at = at.checked_sub(1)?;
    let shown = match record.get(flag_at.checked_sub(1)?..=flag_at)? {
        [1, 0] => false,
        [1, 1] => true,
        _ => return None,
    };
    let opacity = View::f32_le_at(record, at.checked_add(BODY_DISPLAY_UNSET_RUN.len())?)?;
    (0.0..=1.0).contains(&opacity).then_some(BodyDisplay {
        flag_offset: u64_from_index(start.checked_add(flag_at)?),
        shown,
        opacity,
        record_version,
    })
}

fn body_displays(
    bytes: &[u8],
    metadata: &crate::metastream::MetaStream,
) -> Result<HashMap<u64, BodyDisplay>, CodecError> {
    let mut versions = metadata
        .typed_versions(cadmpeg_f3d_native::records::presentation::BODY_PRESENTATION_TYPE_GUID);
    versions
        .retain(|_, version| version.is_some_and(|version| version >= BODY_DISPLAY_FIRST_VERSION));
    if versions.is_empty() {
        return Ok(HashMap::new());
    }
    Ok(
        crate::metastream::primary_record_frames(metadata, bytes.len())?
            .into_iter()
            .filter_map(|frame| {
                Some((
                    frame.entity_id,
                    body_display(
                        bytes,
                        frame.start,
                        frame.end,
                        (*versions.get(&frame.entity_id)?)?,
                    )?,
                ))
            })
            .collect(),
    )
}

pub(crate) fn decode_all_body_visibility(
    scan: &ContainerScan,
) -> Result<HashMap<(String, u64), DecodedBodyVisibility>, CodecError> {
    let mut out = HashMap::new();
    for SelectedStream {
        name,
        bytes,
        metadata,
        maps,
    } in select_model_streams(scan)?.1
    {
        let hidden_by_entity = browser_node_visibility(
            name,
            bytes,
            &metadata,
            super::meta::scan_design_primary_frames(scan, name, &metadata),
            &HashSet::new(),
            &mut Vec::new(),
        )?;
        let displays = body_displays(bytes, &metadata)?;
        for record in maps {
            for binding in record.bindings {
                let Some(node) = hidden_by_entity.get(&binding.entity_suffix) else {
                    continue;
                };
                let key = record.blob_name.clone();
                let stream = name.to_owned();
                out.insert(
                    (key, binding.asm_key),
                    DecodedBodyVisibility {
                        stream,
                        byte_offset: node.byte_offset,
                        asm_body_key_offset: u64_from_index(binding.asm_key_offset),
                        entity_suffix: binding.entity_suffix,
                        browser_node_entity: node.entity,
                        visible: !node.hidden,
                        display: displays.get(&binding.entity_suffix).copied(),
                    },
                );
            }
        }
    }
    Ok(out)
}

#[derive(Debug, Clone, Copy)]
struct BrowserNodeVisibility {
    entity: u64,
    byte_offset: u64,
    hidden: bool,
}

/// The browser node that states the visibility of each body entity. One loss
/// names the entities of `mapped` that two nodes state.
fn browser_node_visibility(
    entry_name: &str,
    bytes: &[u8],
    meta: &crate::metastream::MetaStream,
    primary_frames: Result<Vec<super::meta::DesignPrimaryFrame<'_>>, CodecError>,
    mapped: &HashSet<u64>,
    losses: &mut Vec<LossNote>,
) -> Result<HashMap<u64, BrowserNodeVisibility>, CodecError> {
    use crate::design::decode::presentation::{body_presentations, browser_nodes};
    let parts = primary_frames.and_then(|frames| {
        let nodes = browser_nodes(bytes, meta, &frames, losses)?;
        let presentations = body_presentations(bytes, meta, &nodes, &frames, losses)?;
        Ok((nodes, presentations))
    });
    let parts = super::record::recover_partial(
        parts,
        losses,
        F3dLossCode::BodyPresentationUnread,
        format_args!("the browser nodes of Design stream `{entry_name}`"),
    )?;
    let Some((nodes, presentations)) = parts else {
        return Ok(HashMap::new());
    };
    let (out, ambiguous) = node_visibility(&nodes, &presentations);
    let mut unassigned = NamedRecords::default();
    for entity in ambiguous.iter().filter(|entity| mapped.contains(entity)) {
        unassigned.push(&format!("{entry_name}: {entity}"));
    }
    if !unassigned.is_empty() {
        losses.push(F3dLossCode::BodyVisibilityAmbiguous.note_records(
            &unassigned,
            "body entities have two browser nodes; their visibility is not assigned.",
        ));
    }
    Ok(out)
}

fn node_visibility(
    nodes: &[crate::design::decode::presentation::BrowserNodeRecord],
    presentations: &[crate::design::decode::presentation::BodyPresentation],
) -> (
    HashMap<u64, BrowserNodeVisibility>,
    std::collections::BTreeSet<u64>,
) {
    let mut by_entity = FastMap::<u64, Vec<_>>::default();
    for node in nodes {
        by_entity.entry(node.entity_suffix).or_default().push(node);
    }
    let mut out = HashMap::new();
    let mut ambiguous = std::collections::BTreeSet::new();
    for (entity, candidates) in by_entity {
        let mut linked = presentations
            .iter()
            .filter(|presentation| presentation.entity_suffix == entity)
            .filter_map(|presentation| presentation.browser_node.as_ref())
            .collect::<Vec<_>>();
        linked.sort_by_key(|node| node.record_index);
        linked.dedup_by_key(|node| node.record_index);
        let (([node], _) | ([], [node])) = (linked.as_slice(), candidates.as_slice()) else {
            ambiguous.insert(entity);
            continue;
        };
        out.insert(
            entity,
            BrowserNodeVisibility {
                entity: u64::from(node.record_index),
                byte_offset: node.hidden_offset,
                hidden: node.hidden,
            },
        );
    }
    (out, ambiguous)
}

#[cfg(test)]
pub(crate) fn scanned_browser_node_entities(bytes: &[u8], workers: usize) -> FastMap<String, u64> {
    let mut entities = FastMap::default();
    let mut ambiguous = FastSet::default();
    for record in scan_browser_node_identities(bytes, workers) {
        let key = record.guid.to_ascii_lowercase();
        if let Some(previous) = entities.get(&key) {
            if *previous != record.entity_suffix && !ambiguous.contains(&key) {
                ambiguous.insert(key);
            }
        } else {
            entities.insert(key, record.entity_suffix);
        }
    }
    entities.retain(|guid, _| !ambiguous.contains(guid));
    entities
}

#[cfg(test)]
#[derive(Debug)]
struct ScannedBrowserNodeIdentity {
    guid: String,
    entity_suffix: u64,
}

#[cfg(test)]
const GUID_LEN_NEEDLE: [u8; 4] = [36, 0, 0, 0];
#[cfg(test)]
static GUID_LEN_FINDER: std::sync::LazyLock<memchr::memmem::Finder<'static>> =
    std::sync::LazyLock::new(|| memchr::memmem::Finder::new(&GUID_LEN_NEEDLE));

#[cfg(test)]
fn has_lp_ascii_guid(bytes: &[u8], start: usize) -> bool {
    let Some(payload) = start.checked_add(4).and_then(|s| {
        s.checked_add(const { 36 * 2 })
            .and_then(|e| bytes.get(s..e))
    }) else {
        return false;
    };
    for (i, pair) in payload.chunks_exact(2).enumerate() {
        if pair[1] != 0 {
            return false;
        }
        let b = pair[0];
        let ok = if matches!(i, 8 | 13 | 18 | 23) {
            b == b'-'
        } else {
            b.is_ascii_hexdigit()
        };
        if !ok {
            return false;
        }
    }
    true
}

#[cfg(test)]
fn scan_browser_node_identities(bytes: &[u8], workers: usize) -> Vec<ScannedBrowserNodeIdentity> {
    const MIN_TAIL: usize = 4 + 36 * 2 + 2 + 9;
    const PARALLEL_THRESHOLD: usize = 256 * 1024;
    const MIN_CHUNK_SIZE: usize = 64 * 1024;
    const NEEDLE_OVERLAP: usize = GUID_LEN_NEEDLE.len() - 1;
    let Some(limit) = bytes
        .len()
        .checked_sub(MIN_TAIL)
        .and_then(|n| n.checked_add(1_usize))
    else {
        return Vec::new();
    };
    let finder = &*GUID_LEN_FINDER;
    let scan_range = |start: usize, end: usize| {
        let mut out = Vec::new();
        let search_end = end
            .checked_add(NEEDLE_OVERLAP)
            .map_or(bytes.len(), |s| s.min(bytes.len()));
        let mut from = start;
        while from < end {
            let Some(rel) = finder.find(&bytes[from..search_end]) else {
                break;
            };
            let Some(at) = from.checked_add(rel) else {
                break;
            };
            if at >= end {
                break;
            }
            let Some(next) = at.checked_add(1_usize) else {
                break;
            };
            from = next;
            if !has_lp_ascii_guid(bytes, at) {
                continue;
            }
            if let Some(payload) = super::presentation::parse_browser_node_from_guid(bytes, at) {
                out.push(ScannedBrowserNodeIdentity {
                    guid: payload.guid,
                    entity_suffix: payload.entity_suffix,
                });
            }
        }
        out
    };
    if workers <= 1 || bytes.len() < PARALLEL_THRESHOLD {
        return scan_range(0, limit);
    }
    let Some(chunk_size) = limit
        .checked_sub(1_usize)
        .and_then(|n| n.checked_div(workers))
        .and_then(|n| n.checked_add(1_usize))
        .map(|n| n.max(MIN_CHUNK_SIZE))
    else {
        return scan_range(0, limit);
    };
    let ranges: Vec<(usize, usize)> = (0..limit)
        .step_by(chunk_size)
        .map(|s| (s, s.checked_add(chunk_size).map_or(limit, |e| e.min(limit))))
        .collect();
    let chunks = cadmpeg_core::parallelism::Schedule::at_once(workers).map(ranges.len(), |idx| {
        let (s, e) = ranges[idx];
        scan_range(s, e)
    });
    let total = chunks
        .iter()
        .map(Vec::len)
        .try_fold(0_usize, usize::checked_add);
    let mut out = total.map_or_else(Vec::new, Vec::with_capacity);
    for chunk in chunks {
        out.extend(chunk);
    }
    out
}

#[cfg(test)]
mod tests {
    use cadmpeg_core::decode::u64_from_index;

    use std::io::{Cursor, Write};

    use zip::CompressionMethod;

    use super::{
        body_bindings, snapshot_body_map_records, BodyBinding, BodyMapRecord, BrowserNodeVisibility,
    };
    use crate::design::test_support::{design_type, primary_record};
    use crate::loss::F3dLossCode;
    use crate::test_support::indexed_header;
    use crate::test_support::manifest_fixture::write_synthetic_manifests;
    use crate::test_support::push_reference_u64;
    use crate::test_support::zip_fixture::with_scan;
    use cadmpeg_f3d_native::bytes::lp_utf16_bytes;
    use cadmpeg_f3d_native::records::entity_header::DESIGN_MODULE_BODY;
    use cadmpeg_f3d_native::records::entity_header::DESIGN_MODULE_FUSION;
    use cadmpeg_f3d_native::records::presentation::{
        APPEARANCE_LIBRARY_ID, BODY_PRESENTATION_BASE_TYPE_GUID, BODY_PRESENTATION_TYPE_GUID,
        BODY_PRESENTATION_TYPE_VERSION, BODY_SCENE_NODE_TYPE_GUID, BODY_SCENE_NODE_TYPE_VERSION,
        BREP_CONTAINER_TYPE_GUID, BREP_CONTAINER_TYPE_VERSION, BROWSER_NODE_BASE_TYPE_GUID,
        BROWSER_NODE_TYPE_GUID, BROWSER_NODE_TYPE_VERSION, PHYSICAL_MATERIAL_LIBRARY_ID,
    };

    #[test]
    fn body_display_reads_one_run_with_admitted_neighbours() {
        use crate::test_support::body_display_fixture::display_members;

        let read = |record: &[u8]| super::body_display(record, 0, record.len(), 19);
        let display = read(&display_members(0, 0.25)).expect("one run");
        assert_eq!(
            (display.flag_offset, display.shown, display.opacity),
            (1, false, 0.25)
        );
        let mut leading = display_members(1, 1.0);
        leading[0] = 0;
        for refused in [
            Vec::new(),
            leading,
            display_members(2, 1.0),
            display_members(1, 1.5),
            display_members(1, f32::NAN),
            [display_members(1, 1.0), display_members(1, 1.0)].concat(),
        ] {
            assert_eq!(read(&refused), None);
        }
    }

    #[test]
    fn body_members_decode_one_member_identity() {
        const ENTRY: &str = "FusionAssetName[Active]/Design1/BulkStream.dat";
        let mut bulk = Vec::new();
        bulk.extend_from_slice(&10_u32.to_le_bytes());
        bulk.extend_from_slice(b"BodiesRoot");
        bulk.extend_from_slice(&0_u16.to_le_bytes());
        bulk.extend_from_slice(&10_u32.to_le_bytes());
        bulk.extend_from_slice(b"BodiesRoot");
        bulk.extend_from_slice(&1_u32.to_le_bytes());
        let member_offset = bulk.len();
        bulk.push(1);
        bulk.extend_from_slice(&9_u64.to_le_bytes());
        bulk.extend_from_slice(&2_u16.to_le_bytes());
        bulk.push(0);
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        let stored = cadmpeg_container::member_options(CompressionMethod::Stored);
        write_synthetic_manifests(&mut zip, stored);
        zip.start_file(ENTRY, stored).unwrap();
        zip.write_all(&bulk).unwrap();
        let archive = zip.finish().unwrap().into_inner();
        with_scan(&archive, |scan| {
            let mut losses = Vec::new();
            let members = super::decode_body_members(scan, &mut losses).unwrap();
            assert!(losses.is_empty());
            assert_eq!(members.len(), 1);
            assert_eq!(
                members[0].id(),
                &cadmpeg_f3d_native::ids::native_design_body_member_id(ENTRY, member_offset)
            );
        });
        let mut typed = bulk[..member_offset - 4].to_vec();
        typed.extend_from_slice(&2_u32.to_le_bytes());
        for target in [9_u32, 12] {
            crate::test_support::typed_reference_scopes::typed_reference(&mut typed, target);
        }
        typed.push(0);
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        write_synthetic_manifests(&mut zip, stored);
        zip.start_file(ENTRY, stored).unwrap();
        zip.write_all(&typed).unwrap();
        let archive = zip.finish().unwrap().into_inner();
        with_scan(&archive, |scan| {
            let mut losses = Vec::new();
            let members = super::decode_body_members(scan, &mut losses).unwrap();
            assert!(losses.is_empty());
            let suffixes = members.iter().map(|member| member.entity_suffix);
            assert_eq!(suffixes.collect::<Vec<_>>(), [9, 12]);
        });
        let mut bad = bulk;
        bad[member_offset] = 9;
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        write_synthetic_manifests(&mut zip, stored);
        zip.start_file(ENTRY, stored).unwrap();
        zip.write_all(&bad).unwrap();
        let bad_archive = zip.finish().unwrap().into_inner();
        with_scan(&bad_archive, |scan| {
            let mut losses = Vec::new();
            let members = super::decode_body_members(scan, &mut losses).unwrap();
            assert!(members.is_empty());
            assert_eq!(
                losses.iter().map(|loss| &loss.code).collect::<Vec<_>>(),
                [&F3dLossCode::BodyMembersUnreadable.kind()]
            );
        });
    }

    fn push_entity_header(out: &mut Vec<u8>, class_tag: &str, entity: u64) {
        out.extend_from_slice(&3u32.to_le_bytes());
        out.extend_from_slice(class_tag.as_bytes());
        out.extend_from_slice(&entity.to_le_bytes());
        out.extend_from_slice(&[0; 6]);
        out.extend(
            lp_utf16_bytes(&format!("0_{entity}"))
                .expect("fixture UTF-16 code-unit count fits u32"),
        );
    }

    fn body_map_bytes(prefix_len: usize, declared_count: u32, pairs: &[(u64, u64)]) -> Vec<u8> {
        let mut out = Vec::new();
        indexed_header(&mut out, *b"256", 900);
        out.extend(std::iter::repeat_n(0, prefix_len));
        out.extend_from_slice(&declared_count.to_le_bytes());
        for (key, suffix) in pairs {
            out.extend_from_slice(&key.to_le_bytes());
            out.extend_from_slice(&suffix.to_le_bytes());
        }
        out.extend_from_slice(&1793u64.to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes());
        out.extend(
            lp_utf16_bytes(if declared_count == 0 {
                ""
            } else {
                "BREP.synthetic.smbh"
            })
            .expect("fixture UTF-16 code-unit count fits u32"),
        );
        out
    }

    fn body_map_metadata() -> crate::metastream::MetaStream {
        crate::metastream::MetaStream {
            types: vec![
                cadmpeg_f3d_native::records::entity_header::SegmentTypeData {
                    byte_offset: 0,
                    type_guid: crate::design::body::BODY_MAP_CARRIER_TYPE_GUID
                        .to_owned()
                        .try_into()
                        .expect("type GUID"),
                    type_guid_offset: 0,
                    base_type_guid:
                        cadmpeg_f3d_native::records::entity_header::BaseTypeGuid::Guid {
                            value: crate::design::body::BODY_MAP_CARRIER_BASE_TYPE_GUID
                                .to_owned()
                                .try_into()
                                .expect("base GUID"),
                            offset: 0,
                        },
                    version: crate::design::body::BODY_MAP_CARRIER_TYPE_VERSION,
                    version_offset: 0,
                    module: DESIGN_MODULE_BODY.into(),
                    entities: cadmpeg_f3d_native::records::identity::ReferenceRun::located(vec![
                        cadmpeg_f3d_native::records::identity::Located {
                            value: 900,
                            offset: 0,
                        },
                    ]),
                },
                design_type(
                    cadmpeg_f3d_native::records::presentation::BREP_CONTAINER_TYPE_GUID,
                    None,
                    0,
                    DESIGN_MODULE_BODY,
                    vec![700],
                ),
            ],
            records: vec![crate::metastream::RecordIndexEntry {
                entity_id: 900,
                bulk_offset: 0,
            }],
            secondary_records: Vec::new(),
        }
    }

    fn push_snapshot_reference(out: &mut Vec<u8>, target: u64, target_type: &str, form: u8) {
        match form {
            1 => {
                out.push(1);
                out.extend_from_slice(&target.to_le_bytes());
                out.extend_from_slice(
                    &(u32::try_from(target_type.len()).expect("fixture value fits u32"))
                        .to_le_bytes(),
                );
                out.extend_from_slice(target_type.as_bytes());
                out.extend_from_slice(&[0, 0]);
            }
            2 => {
                out.extend_from_slice(&[1, 1]);
                out.extend_from_slice(&target.to_le_bytes());
            }
            _ => push_reference_u64(out, target),
        }
    }

    fn snapshot_body_map_bytes_with(
        form: u8,
        pair_count: u32,
        blob_name: &str,
        companion_type: &str,
    ) -> Vec<u8> {
        let entity = 900u64;
        let mut out = Vec::new();
        out.extend_from_slice(&3u32.to_le_bytes());
        out.extend_from_slice(b"256");
        out.extend_from_slice(&entity.to_le_bytes());
        out.extend_from_slice(&[0; 6]);
        push_snapshot_reference(&mut out, entity + 1, companion_type, form);
        if form == 2 {
            out.extend_from_slice(&[0, 0]);
        }
        out.extend_from_slice(&pair_count.to_le_bytes());
        if pair_count != 0 {
            out.extend_from_slice(&7u64.to_le_bytes());
            out.extend_from_slice(&500u64.to_le_bytes());
        }
        push_snapshot_reference(
            &mut out,
            700,
            cadmpeg_f3d_native::records::presentation::BREP_CONTAINER_TYPE_GUID,
            form,
        );
        if form == 2 {
            out.extend_from_slice(&[0, 0, 0]);
        } else {
            out.push(0);
        }
        out.extend(lp_utf16_bytes(blob_name).expect("fixture UTF-16 code-unit count fits u32"));
        out
    }

    fn snapshot_body_map_bytes(form: u8) -> Vec<u8> {
        snapshot_body_map_bytes_with(
            form,
            1,
            "BREP.snapshot.smb",
            crate::design::body::SNAPSHOT_BODY_LIST_TYPE_GUID,
        )
    }

    fn snapshot_body_map_metadata() -> crate::metastream::MetaStream {
        crate::metastream::MetaStream {
            types: vec![
                design_type(
                    crate::design::body::SNAPSHOT_BODY_MAP_CARRIER_TYPE_GUID,
                    Some(crate::design::body::BODY_MAP_CARRIER_BASE_TYPE_GUID),
                    1,
                    DESIGN_MODULE_BODY,
                    vec![900],
                ),
                design_type(
                    crate::design::body::SNAPSHOT_BODY_LIST_TYPE_GUID,
                    None,
                    0,
                    DESIGN_MODULE_BODY,
                    vec![901],
                ),
                design_type(
                    cadmpeg_f3d_native::records::presentation::BODY_PRESENTATION_TYPE_GUID,
                    None,
                    0,
                    DESIGN_MODULE_BODY,
                    vec![500],
                ),
                design_type(
                    cadmpeg_f3d_native::records::presentation::BREP_CONTAINER_TYPE_GUID,
                    None,
                    0,
                    DESIGN_MODULE_BODY,
                    vec![700],
                ),
            ],
            records: vec![primary_record(900, 0)],
            secondary_records: Vec::new(),
        }
    }

    fn snapshot_selection_archive(
        carriers: &[(&str, u32)],
        archive_names: &[&str],
        truncate_last: bool,
    ) -> Vec<u8> {
        let mut bulk = Vec::new();
        let mut records = Vec::new();
        let mut entities = Vec::new();
        let mut companions = Vec::new();
        for (ordinal, (name, pair_count)) in carriers.iter().enumerate() {
            let entity = 900 + u64_from_index(ordinal) * 10;
            records.push((entity, u64_from_index(bulk.len())));
            entities.push(entity);
            companions.push(entity + 1);
            let mut frame = snapshot_body_map_bytes_with(
                0,
                *pair_count,
                name,
                crate::design::body::SNAPSHOT_BODY_LIST_TYPE_GUID,
            );
            frame[7..15].copy_from_slice(&entity.to_le_bytes());
            frame[22..30].copy_from_slice(&(entity + 1).to_le_bytes());
            bulk.extend(frame);
        }
        if truncate_last {
            bulk.pop();
        }
        let meta = crate::test_support::streams_fixture::design_metastream_with_records(
            &[
                (
                    crate::design::body::SNAPSHOT_BODY_MAP_CARRIER_TYPE_GUID,
                    crate::design::body::BODY_MAP_CARRIER_BASE_TYPE_GUID,
                    1,
                    DESIGN_MODULE_BODY,
                    &entities,
                ),
                (
                    crate::design::body::SNAPSHOT_BODY_LIST_TYPE_GUID,
                    "",
                    0,
                    DESIGN_MODULE_BODY,
                    &companions,
                ),
                (
                    BODY_PRESENTATION_TYPE_GUID,
                    "",
                    0,
                    DESIGN_MODULE_BODY,
                    &[500],
                ),
                (BREP_CONTAINER_TYPE_GUID, "", 0, DESIGN_MODULE_BODY, &[700]),
            ],
            &records,
        );
        let mut names = archive_names.to_vec();
        names.sort_unstable();
        names.dedup();
        let breps: Vec<_> = names.into_iter().map(|name| (name, &[0][..])).collect();
        crate::test_support::body_map_fixture::f3d_with_breps_and_design(&breps, &bulk, &meta)
    }

    fn snapshot_record(name: &str, entities: &[u64]) -> BodyMapRecord {
        BodyMapRecord {
            blob_name: name.to_owned(),
            blob_name_offset: 0,
            container: None,
            bindings: entities
                .iter()
                .enumerate()
                .map(|(ordinal, entity)| BodyBinding {
                    asm_key: u64::try_from(ordinal).unwrap(),
                    asm_key_offset: ordinal * 16,
                    entity_suffix_offset: ordinal * 16 + 8,
                    entity_suffix: *entity,
                })
                .collect(),
        }
    }

    #[test]
    fn the_bodies_of_a_flagged_base_feature_are_a_loss_that_names_them() {
        let selected = [snapshot_record("BREP.a.smb", &[238, 240])];
        let loss = super::flagged_selection_loss("Design1/BulkStream.dat", Some(&selected))
            .expect("a flagged selection");
        assert_eq!(
            loss.code,
            F3dLossCode::FlaggedBaseFeatureBodySelected.kind()
        );
        assert!(
            loss.message.contains("Design1/BulkStream.dat")
                && loss.message.contains("body entities 238, 240."),
            "{}",
            loss.message
        );
        assert!(super::flagged_selection_loss("Design1/BulkStream.dat", None).is_none());
    }

    /// The visibility states of a stream whose body maps name `mapped`, and
    /// the codes of its losses.
    fn stated_visibility(
        bytes: &[u8],
        meta: &crate::metastream::MetaStream,
        mapped: &[u64],
    ) -> (
        std::collections::HashMap<u64, BrowserNodeVisibility>,
        Vec<cadmpeg_ir::report::loss::LossKind>,
    ) {
        let mut losses = Vec::new();
        let visibility = super::browser_node_visibility(
            "BulkStream.dat",
            bytes,
            meta,
            crate::design::decode::meta::design_primary_frames(bytes, meta),
            &mapped.iter().copied().collect(),
            &mut losses,
        )
        .unwrap();
        (
            visibility,
            losses.into_iter().map(|loss| loss.code).collect(),
        )
    }

    #[track_caller]
    fn assert_selection_reports_blobs(archive: &[u8], blobs: &[&str], losses: usize) {
        let selection = with_scan(archive, super::design_model_selection).unwrap();
        assert_eq!(selection.blob_names, blobs);
        assert_eq!(selection.losses.len(), losses);
        for loss in selection.losses {
            assert_eq!(loss.code, F3dLossCode::BodyMapBlobUnmatched.kind());
        }
    }

    #[test]
    fn snapshot_selection_classifies_each_archive_basename_once() {
        let archive = snapshot_selection_archive(
            &[("BREP.first.smb", 1), ("BREP.second.smb", 1)],
            &["BREP.first.smb", "BREP.second.smb"],
            false,
        );
        with_scan(&archive, |scan| {
            let selection = super::design_model_selection(scan).unwrap();
            assert_eq!(selection.blob_names, ["BREP.first.smb", "BREP.second.smb"]);
            assert_eq!(selection.body_count, Some(2));
            assert!(!selection.explicitly_empty);
        });
    }

    #[test]
    fn snapshot_selection_admits_an_absent_zero_pair_blob() {
        let archive = snapshot_selection_archive(
            &[("BREP.first.smb", 1), ("BREP.empty.smb", 0)],
            &["BREP.first.smb"],
            false,
        );
        with_scan(&archive, |scan| {
            assert_eq!(
                super::design_model_selection(scan).unwrap().blob_names,
                ["BREP.first.smb"]
            );
        });
    }

    #[test]
    fn a_populated_map_of_an_absent_blob_is_a_loss_and_keeps_the_other_blob() {
        assert_selection_reports_blobs(
            &snapshot_selection_archive(
                &[("BREP.absent.smb", 1), ("BREP.first.smb", 1)],
                &["BREP.first.smb"],
                false,
            ),
            &["BREP.first.smb"],
            1,
        );
    }

    #[test]
    fn the_first_of_two_maps_and_of_two_entries_of_one_basename_stands() {
        assert_selection_reports_blobs(
            &snapshot_selection_archive(
                &[("BREP.synthetic.smb", 1); 2],
                &["BREP.synthetic.smb", "other/BREP.synthetic.smb"],
                false,
            ),
            &["BREP.synthetic.smb"],
            2,
        );
    }

    #[test]
    fn snapshot_body_map_accepts_every_reference_envelope() {
        for form in 0..=2 {
            let records = snapshot_body_map_records(
                &snapshot_body_map_bytes(form),
                &snapshot_body_map_metadata(),
                &mut Vec::new(),
            )
            .expect("typed snapshot body map");
            assert_eq!(records.len(), 1);
            assert_eq!(records[0].blob_name, "BREP.snapshot.smb");
            assert_eq!(records[0].bindings.len(), 1);
            assert_eq!(records[0].bindings[0].asm_key, 7);
            assert_eq!(records[0].bindings[0].entity_suffix, 500);
        }
    }

    #[test]
    fn snapshot_body_map_rejects_contradictory_inline_type() {
        let bytes = snapshot_body_map_bytes_with(
            1,
            1,
            "BREP.snapshot.smb",
            cadmpeg_f3d_native::records::presentation::BREP_CONTAINER_TYPE_GUID,
        );
        assert!(
            snapshot_body_map_records(&bytes, &snapshot_body_map_metadata(), &mut Vec::new())
                .expect("mixed carrier family")
                .is_empty()
        );
    }

    #[test]
    fn an_unread_body_map_is_one_loss_and_keeps_the_other_map() {
        let located = |value| cadmpeg_f3d_native::records::identity::Located { value, offset: 0 };
        let mut bytes = body_map_bytes(10, 1, &[(7, 500)]);
        let second = bytes.len();
        bytes.extend(body_map_bytes(10, 1, &[(8, 501)]));
        let mut meta = body_map_metadata();
        meta.types[0].entities =
            cadmpeg_f3d_native::records::identity::ReferenceRun::located(vec![
                located(900),
                located(901),
            ]);
        meta.records.push(primary_record(901, second));
        let mut losses = Vec::new();
        let read = super::body_map_carriers(&bytes, &meta, &mut losses).unwrap();
        assert_eq!(read.maps.len(), 1, "the header of 901 names another record");
        assert_eq!(read.maps[0].bindings[0].entity_suffix, 500);
        assert_eq!(losses.len(), 1);
        assert_eq!(losses[0].code, F3dLossCode::BodyMapUnread.kind());
    }

    #[test]
    fn body_map_count_is_bounded_by_the_stream_not_sixty_four_pairs() {
        let pairs = (0u64..65)
            .map(|ordinal| (1000 + ordinal, (1u64 << 40) + ordinal))
            .collect::<Vec<_>>();
        let bindings = body_bindings(&body_map_bytes(10, 65, &pairs), &body_map_metadata())
            .expect("65-pair body map");
        assert_eq!(bindings.len(), 65);
        assert_eq!(bindings[0].asm_key, 1000);
        assert_eq!(bindings[64].asm_key, 1064);
        assert_eq!(bindings[64].entity_suffix, (1u64 << 40) + 64);
    }

    #[test]
    fn empty_modern_map_without_any_brep_is_an_explicit_empty_selection() {
        let bulk = body_map_bytes(10, 0, &[]);
        let meta = crate::test_support::streams_fixture::design_metastream_with_records(
            &[(
                crate::design::body::BODY_MAP_CARRIER_TYPE_GUID,
                crate::design::body::BODY_MAP_CARRIER_BASE_TYPE_GUID,
                crate::design::body::BODY_MAP_CARRIER_TYPE_VERSION,
                DESIGN_MODULE_BODY,
                &[900],
            )],
            &[(900, 0)],
        );
        let archive =
            crate::test_support::body_map_fixture::f3d_with_breps_and_design(&[], &bulk, &meta);
        with_scan(&archive, |scan| {
            let selection = super::design_model_selection(scan).unwrap();
            assert!(selection.explicitly_empty);
            assert_eq!(selection.body_count, Some(0));
            assert!(selection.blob_names.is_empty());
        });
    }

    #[test]
    fn body_map_header_prevents_a_high_word_count_alias() {
        let bytes = body_map_bytes(10, 2, &[(10, (1u64 << 32) + 77), (20, 30)]);
        let bindings =
            body_bindings(&bytes, &body_map_metadata()).expect("typed two-pair body map");
        assert_eq!(bindings.len(), 2);
        assert_eq!(bindings[0].entity_suffix, (1u64 << 32) + 77);
        assert_eq!(bindings[1].asm_key, 20);
    }

    #[test]
    fn composed_body_map_outputs_decode_visibility_names_and_bindings() {
        const PREFIX: &str = "FusionAssetName[Active]/Design1/";
        const BREP: &str = "FusionAssetName[Active]/Breps.BlobParts/BREP.synthetic.smbh";
        let mut bulk = body_map_bytes(10, 1, &[(7, 42)]);
        let browser_offset = bulk.len();
        push_browser_node(
            &mut bulk,
            100,
            "11111111-2222-8333-A444-555555555555",
            false,
            42,
        );
        let metadata = crate::test_support::streams_fixture::design_metastream_with_records(
            &[
                (
                    crate::design::body::BODY_MAP_CARRIER_TYPE_GUID,
                    crate::design::body::BODY_MAP_CARRIER_BASE_TYPE_GUID,
                    crate::design::body::BODY_MAP_CARRIER_TYPE_VERSION,
                    DESIGN_MODULE_BODY,
                    &[900],
                ),
                (
                    BROWSER_NODE_TYPE_GUID,
                    BROWSER_NODE_BASE_TYPE_GUID,
                    BROWSER_NODE_TYPE_VERSION,
                    DESIGN_MODULE_FUSION,
                    &[100],
                ),
            ],
            &[(900, 0), (100, u64_from_index(browser_offset))],
        );
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        let stored = cadmpeg_container::member_options(CompressionMethod::Stored);
        write_synthetic_manifests(&mut zip, stored);
        zip.start_file(format!("{PREFIX}BulkStream.dat"), stored)
            .unwrap();
        zip.write_all(&bulk).unwrap();
        zip.start_file(format!("{PREFIX}MetaStream.dat"), stored)
            .unwrap();
        zip.write_all(&metadata).unwrap();
        zip.start_file(BREP, stored).unwrap();
        zip.write_all(&[0]).unwrap();
        let archive = zip.finish().unwrap().into_inner();
        with_scan(&archive, |scan| {
            let visibility = super::decode_all_body_visibility(scan).unwrap();
            assert!(
                visibility
                    .get(&("BREP.synthetic.smbh".to_owned(), 7))
                    .unwrap()
                    .visible
            );
            let names = super::design_model_selection(scan).unwrap().blob_names;
            assert_eq!(names, ["BREP.synthetic.smbh"]);
            let bindings = super::decode_design_body_bindings(
                &cadmpeg_core::decode::test_support::service_decode_context(),
                scan,
                None,
                &[],
                &std::collections::BTreeSet::new(),
            )
            .unwrap();
            assert_eq!(bindings.len(), 1);
        });
    }

    #[test]
    fn a_design_stream_with_an_unread_record_index_leaves_the_other_stream_bound() {
        let carrier = &[(
            crate::design::body::BODY_MAP_CARRIER_TYPE_GUID,
            crate::design::body::BODY_MAP_CARRIER_BASE_TYPE_GUID,
            crate::design::body::BODY_MAP_CARRIER_TYPE_VERSION,
            DESIGN_MODULE_BODY,
            &[900][..],
        )];
        let metastream = crate::test_support::streams_fixture::design_metastream_with_records;
        let bulk = body_map_bytes(10, 1, &[(7, 42)]);
        let readable = metastream(carrier, &[(900, 0)]);
        let past_the_end = metastream(&[], &[(100, 4096)]);
        let archive = crate::test_support::body_map_fixture::f3d_with_breps_design_and_assets(
            &[("BREP.synthetic.smbh", &[0])],
            &bulk,
            &readable,
            &[
                (
                    "FusionAssetName[Active]/FusionDesignSegmentType2/BulkStream.dat",
                    &[0; 32],
                ),
                (
                    "FusionAssetName[Active]/FusionDesignSegmentType2/MetaStream.dat",
                    &past_the_end,
                ),
            ],
        );
        with_scan(&archive, |scan| {
            let ctx = cadmpeg_core::decode::test_support::service_decode_context();
            let (_, bindings) = super::design_model_selection_and_bindings(&ctx, scan).unwrap();
            assert_eq!(bindings.len(), 1);
            assert_eq!(bindings[0].entity_suffix, 42);
            let given_up = crate::design::decode::meta::primary_frames_given_up(scan).unwrap();
            assert_eq!(
                given_up
                    .iter()
                    .map(crate::design::decode::record::GivenUpFrame::span)
                    .collect::<Vec<_>>(),
                [(
                    "FusionAssetName[Active]/FusionDesignSegmentType2/BulkStream.dat",
                    0..32
                )]
            );
        });
    }

    fn bindings_with_consumer(
        pairs: &[(u64, u64, Option<bool>)],
        container: crate::test_support::component_body_fixture::HistoryOnlyContainer<'_>,
        bound_cluster: bool,
        consumer: Option<crate::test_support::component_body_fixture::BodyConsumer<'_>>,
    ) -> Vec<(u64, bool)> {
        const PREFIX: &str = "FusionAssetName[Active]/Design1/";
        const BLOB: &str = "BREP.synthetic.smbh";
        let (bulk, metadata) =
            crate::test_support::component_body_fixture::history_only_pairs_with_consumer(
                BLOB,
                pairs,
                container,
                bound_cluster,
                consumer,
            );
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        let stored = cadmpeg_container::member_options(CompressionMethod::Stored);
        write_synthetic_manifests(&mut zip, stored);
        zip.start_file(format!("{PREFIX}BulkStream.dat"), stored)
            .unwrap();
        zip.write_all(&bulk).unwrap();
        zip.start_file(format!("{PREFIX}MetaStream.dat"), stored)
            .unwrap();
        zip.write_all(&metadata).unwrap();
        zip.start_file(
            format!("FusionAssetName[Active]/Breps.BlobParts/{BLOB}"),
            stored,
        )
        .unwrap();
        zip.write_all(&[0]).unwrap();
        let archive = zip.finish().unwrap().into_inner();
        let mut out = Vec::new();
        with_scan(&archive, |scan| {
            out = super::decode_design_body_bindings(
                &cadmpeg_core::decode::test_support::service_decode_context(),
                scan,
                None,
                &[],
                &std::collections::BTreeSet::new(),
            )
            .unwrap()
            .iter()
            .map(|binding| (binding.entity_suffix, binding.history_only))
            .collect();
        });
        out.sort_unstable();
        out
    }

    #[test]
    fn a_consumer_removes_only_the_pair_it_names() {
        use crate::design::decode::body_consumers::COMBINE_TYPE_GUID;
        use crate::test_support::component_body_fixture::{
            BodyConsumer, HistoryOnlyContainer as Container,
        };
        assert_eq!(
            bindings_with_consumer(
                &[(0, 350, None), (1, 351, Some(true))],
                Container::Lists(&[]),
                true,
                Some(BodyConsumer::of(COMBINE_TYPE_GUID)),
            ),
            [(350, true), (351, false)]
        );
    }

    #[test]
    fn a_join_extrude_consumes_hidden_participants_beside_a_kept_one() {
        use crate::test_support::component_body_fixture::{
            BodyConsumer, HistoryOnlyContainer as Container,
        };
        const JOIN: u32 = 1;
        let pairs = [(0, 350, None), (1, 351, None)];
        for (container, others, expected) in [
            (Container::Lists(&[]), &[][..], [(350, false), (351, false)]),
            (
                Container::Lists(&[]),
                &[(1, 351)][..],
                [(350, false), (351, false)],
            ),
            (
                Container::Lists(&[]),
                &[(0, 351)][..],
                [(350, true), (351, false)],
            ),
            (
                Container::Lists(&[351]),
                &[(1, 351)][..],
                [(350, true), (351, false)],
            ),
        ] {
            let selected = BodyConsumer {
                others,
                ..BodyConsumer::extrude(JOIN)
            };
            assert_eq!(
                bindings_with_consumer(&pairs, container, true, Some(selected)),
                expected,
                "{others:?}"
            );
        }
    }

    #[test]
    fn history_only_pair_requires_complete_memberships_that_omit_a_hidden_entity() {
        use crate::test_support::component_body_fixture::{
            history_only_design, HistoryOnlyContainer as Container,
        };
        const PREFIX: &str = "FusionAssetName[Active]/Design1/";
        const BLOB: &str = "BREP.synthetic.smbh";
        for (hidden, container, history_only, owned) in [
            (Some(true), Container::Lists(&[]), true, false),
            (Some(false), Container::Lists(&[]), false, false),
            (None, Container::Lists(&[]), false, false),
            (Some(true), Container::Lists(&[350]), false, true),
            (Some(true), Container::Absent, false, false),
            (Some(true), Container::Malformed, false, false),
            (Some(true), Container::OtherVersion(&[]), false, false),
            (Some(true), Container::ListsAndMalformed, false, false),
        ] {
            let (bulk, metadata) = history_only_design(BLOB, hidden, container);
            let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
            let stored = cadmpeg_container::member_options(CompressionMethod::Stored);
            write_synthetic_manifests(&mut zip, stored);
            zip.start_file(format!("{PREFIX}BulkStream.dat"), stored)
                .unwrap();
            zip.write_all(&bulk).unwrap();
            zip.start_file(format!("{PREFIX}MetaStream.dat"), stored)
                .unwrap();
            zip.write_all(&metadata).unwrap();
            zip.start_file(
                format!("FusionAssetName[Active]/Breps.BlobParts/{BLOB}"),
                stored,
            )
            .unwrap();
            zip.write_all(&[0]).unwrap();
            let archive = zip.finish().unwrap().into_inner();
            with_scan(&archive, |scan| {
                let bindings = super::decode_design_body_bindings(
                    &cadmpeg_core::decode::test_support::service_decode_context(),
                    scan,
                    None,
                    &[],
                    &std::collections::BTreeSet::new(),
                )
                .unwrap();
                let [binding] = bindings.as_slice() else {
                    panic!("one body-map pair: {}", bindings.len());
                };
                assert_eq!(binding.history_only, history_only, "{hidden:?}");
                assert_eq!(binding.component_owner.is_some(), owned, "{hidden:?}");
            });
        }
    }

    fn push_browser_node(
        out: &mut Vec<u8>,
        record_index: u32,
        guid: &str,
        hidden: bool,
        entity: u64,
    ) -> u64 {
        indexed_header(out, *b"257", record_index);
        out.extend_from_slice(&[0; 10]);
        out.extend(lp_utf16_bytes(guid).expect("fixture UTF-16 code-unit count fits u32"));
        let hidden_offset = u64_from_index(out.len());
        out.push(u8::from(hidden));
        out.extend_from_slice(&[1, 1]);
        out.extend_from_slice(&entity.to_le_bytes());
        out.extend_from_slice(&[0, 0]);
        hidden_offset
    }

    #[test]
    fn presentation_guid_selects_visibility_when_suffix_repeats() {
        let entity = 42u64;
        let selected_guid = "11111111-2222-8333-A444-555555555555";
        let competing_guid = "AAAAAAAA-BBBB-8CCC-9DDD-EEEEEEEEEEEE";
        let mut bytes = Vec::new();
        push_entity_header(&mut bytes, "256", entity);
        bytes.extend(
            lp_utf16_bytes(selected_guid).expect("fixture UTF-16 code-unit count fits u32"),
        );
        bytes.extend_from_slice(&[1, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        bytes.extend(
            lp_utf16_bytes("99999999-8888-8777-A666-555555555555")
                .expect("fixture UTF-16 code-unit count fits u32"),
        );
        bytes.extend(
            lp_utf16_bytes(PHYSICAL_MATERIAL_LIBRARY_ID)
                .expect("fixture UTF-16 code-unit count fits u32"),
        );
        bytes.extend(
            lp_utf16_bytes("PrismMaterial-001").expect("fixture UTF-16 code-unit count fits u32"),
        );
        push_reference_u64(&mut bytes, 7);
        bytes.push(0);
        push_reference_u64(&mut bytes, entity + 1);
        bytes.extend(lp_utf16_bytes("Body").expect("fixture UTF-16 code-unit count fits u32"));
        bytes.extend_from_slice(&1.0f32.to_le_bytes());
        bytes.extend_from_slice(&[1, 1]);
        bytes.extend(
            lp_utf16_bytes("12345678-1234-8234-A234-123456789ABC")
                .expect("fixture UTF-16 code-unit count fits u32"),
        );
        bytes.extend(
            lp_utf16_bytes(APPEARANCE_LIBRARY_ID).expect("fixture UTF-16 code-unit count fits u32"),
        );
        let selected_start = bytes.len();
        let selected_offset = push_browser_node(&mut bytes, 100, selected_guid, false, entity);
        let competing_start = bytes.len();
        push_browser_node(&mut bytes, 101, competing_guid, true, entity);

        let meta = crate::metastream::MetaStream {
            types: vec![
                design_type(
                    BODY_PRESENTATION_TYPE_GUID,
                    Some(BODY_PRESENTATION_BASE_TYPE_GUID),
                    BODY_PRESENTATION_TYPE_VERSION,
                    DESIGN_MODULE_BODY,
                    vec![entity],
                ),
                design_type(
                    BROWSER_NODE_TYPE_GUID,
                    Some(BROWSER_NODE_BASE_TYPE_GUID),
                    BROWSER_NODE_TYPE_VERSION,
                    DESIGN_MODULE_FUSION,
                    vec![100, 101],
                ),
                design_type(
                    BREP_CONTAINER_TYPE_GUID,
                    None,
                    BREP_CONTAINER_TYPE_VERSION,
                    "",
                    vec![7],
                ),
                design_type(
                    BODY_SCENE_NODE_TYPE_GUID,
                    None,
                    BODY_SCENE_NODE_TYPE_VERSION,
                    "",
                    vec![entity + 1],
                ),
            ],
            records: vec![
                primary_record(entity, 0),
                primary_record(100, selected_start),
                primary_record(101, competing_start),
            ],
            secondary_records: Vec::new(),
        };
        let visibility = stated_visibility(&bytes, &meta, &[entity]).0;
        let selected = visibility.get(&entity).expect("presentation-selected node");
        assert_eq!(selected.byte_offset, selected_offset);
        assert!(!selected.hidden);

        let mut nodes_only = Vec::new();
        let selected_start = nodes_only.len();
        push_browser_node(&mut nodes_only, 100, selected_guid, false, entity);
        let competing_start = nodes_only.len();
        push_browser_node(&mut nodes_only, 101, competing_guid, true, entity);
        let meta = crate::metastream::MetaStream {
            types: vec![
                design_type(
                    BODY_PRESENTATION_TYPE_GUID,
                    Some(BODY_PRESENTATION_BASE_TYPE_GUID),
                    BODY_PRESENTATION_TYPE_VERSION,
                    DESIGN_MODULE_BODY,
                    Vec::new(),
                ),
                design_type(
                    BROWSER_NODE_TYPE_GUID,
                    Some(BROWSER_NODE_BASE_TYPE_GUID),
                    BROWSER_NODE_TYPE_VERSION,
                    DESIGN_MODULE_FUSION,
                    vec![100, 101],
                ),
            ],
            records: vec![
                primary_record(100, selected_start),
                primary_record(101, competing_start),
            ],
            secondary_records: Vec::new(),
        };
        let (visibility, losses) = stated_visibility(&nodes_only, &meta, &[entity]);
        assert!(
            !visibility.contains_key(&entity),
            "two unjoined typed nodes are ambiguous"
        );
        assert_eq!(losses, [F3dLossCode::BodyVisibilityAmbiguous.kind()]);
        assert_eq!(stated_visibility(&nodes_only, &meta, &[]).1, []);
    }

    fn body_entity(
        entry: &str,
        offset: usize,
        entity_id: &str,
    ) -> cadmpeg_f3d_native::records::entity_header::DesignEntityHeader {
        cadmpeg_f3d_native::records::entity_header::DesignEntityHeader {
            id: format!(
                "{}:design-entity-header#{offset}",
                cadmpeg_f3d_native::ids::native_scope(entry)
            ),
            byte_offset: u64_from_index(offset),
            entity_id: entity_id.to_owned().try_into().unwrap(),
            class_tag: "256".to_owned().try_into().unwrap(),
            optional_slot_present: false,
            registration:
                cadmpeg_f3d_native::records::entity_header::DesignEntityRegistration::new(
                    Some(DESIGN_MODULE_BODY.to_owned()),
                    None,
                    cadmpeg_f3d_native::records::identity::ReferenceRun::unlocated(Vec::new()),
                )
                .unwrap(),
        }
    }

    #[test]
    fn scanned_browser_node_entities_accepts_zero_second_flag_byte() {
        const GUID: &str = "11111111-2222-8333-A444-555555555555";
        let mut bytes = Vec::new();
        bytes.extend(lp_utf16_bytes(GUID).expect("GUID"));
        bytes.extend_from_slice(&[0, 0, 1]);
        bytes.extend_from_slice(&42u64.to_le_bytes());
        bytes.extend_from_slice(&[0, 0]);
        let scanned = super::scanned_browser_node_entities(&bytes, 1);
        assert_eq!(scanned.get(&GUID.to_ascii_lowercase()).copied(), Some(42));
    }

    #[test]
    fn unreadable_body_bounds_keep_the_sibling_entity() {
        const ENTRY: &str = "FusionAssetName[Active]/Design1/BulkStream.dat";
        let mut bulk = Vec::new();
        indexed_header(&mut bulk, *b"256", 7);
        bulk.extend_from_slice(&[0; 5]);
        for record_index in [8, 9, 10] {
            indexed_header(&mut bulk, *b"257", record_index);
            bulk.push(1);
            for value in [4.0_f64, 6.0, 1.5, -1.0, 0.0, -0.25] {
                bulk.extend_from_slice(&value.to_le_bytes());
            }
        }
        let mut invalid = bulk.clone();
        for record_index in [8, 9, 10] {
            let offset = super::indexed_headers_in(&invalid, 0, invalid.len())
                .find(|(_, index)| *index == record_index)
                .unwrap()
                .0
                + 12;
            invalid[offset..offset + 8].copy_from_slice(&f64::MAX.to_le_bytes());
        }
        let sibling_offset = invalid.len();
        for (offset, index) in super::indexed_headers_in(&bulk, 0, bulk.len()).collect::<Vec<_>>() {
            bulk[offset + 7..offset + 11].copy_from_slice(&(index + 100).to_le_bytes());
        }
        invalid.extend_from_slice(&bulk);
        let bulk = invalid;
        let entity = body_entity(ENTRY, 0, "0_7");
        let sibling = body_entity(ENTRY, sibling_offset, "0_107");
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        let stored = cadmpeg_container::member_options(CompressionMethod::Stored);
        write_synthetic_manifests(&mut zip, stored);
        zip.start_file(ENTRY, stored).unwrap();
        zip.write_all(&bulk).unwrap();
        let archive = zip.finish().unwrap().into_inner();
        with_scan(&archive, |scan| {
            let mut given_up = Vec::new();
            let bounds =
                super::decode_body_bounds(scan, &[entity, sibling], &mut given_up).unwrap();
            let [frame] = given_up.as_slice() else {
                panic!("one given-up bounds frame: {given_up:?}");
            };
            assert_eq!(frame.span().0, ENTRY);
            assert_eq!(
                frame.reason().0,
                cadmpeg_ir::unknown::part::Cause::Undecoded
            );
            assert_eq!(bounds.len(), 1);
            assert_eq!(bounds[0].entity_suffix(), 107);
        });
    }

    #[test]
    fn body_bounds_that_two_records_state_are_given_up() {
        const ENTRY: &str = "FusionAssetName[Active]/Design1/BulkStream.dat";
        let mut bulk = Vec::new();
        indexed_header(&mut bulk, *b"256", 7);
        bulk.extend_from_slice(&[0; 5]);
        for record_index in [8, 9, 10] {
            indexed_header(&mut bulk, *b"257", record_index);
            for maximum in [4.0_f64, 5.0] {
                bulk.push(1);
                for value in [maximum, 6.0, 1.5, -1.0, 0.0, -0.25] {
                    bulk.extend_from_slice(&value.to_le_bytes());
                }
            }
        }
        let mut repeated = bulk.clone();
        indexed_header(&mut repeated, *b"257", 8);
        for bulk in [bulk, repeated] {
            let entity = body_entity(ENTRY, 0, "0_7");
            let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
            let stored = cadmpeg_container::member_options(CompressionMethod::Stored);
            write_synthetic_manifests(&mut zip, stored);
            zip.start_file(ENTRY, stored).unwrap();
            zip.write_all(&bulk).unwrap();
            let archive = zip.finish().unwrap().into_inner();
            with_scan(&archive, |scan| {
                let mut given_up = Vec::new();
                let bounds = super::decode_body_bounds(scan, &[entity], &mut given_up).unwrap();
                assert_eq!((bounds.len(), given_up.len()), (0, 1));
            });
        }
    }

    #[test]
    fn bounded_face_record_identity_is_not_a_second_design_id() {
        let mut bytes = Vec::new();
        for _ in 0..2 {
            let mut prefix = [0u8; 27];
            prefix[11..15].copy_from_slice(&309i32.to_le_bytes());
            prefix[23..27].copy_from_slice(&24u32.to_le_bytes());
            bytes.extend_from_slice(&prefix);
            bytes.extend_from_slice(b"bounded_face_recipe_data");
            bytes.extend_from_slice(&(-1i64).to_le_bytes());
        }
        let mut recipes = Vec::new();
        crate::design::decode::body::decode_stream(&bytes, "Design/BulkStream.dat", &mut recipes)
            .unwrap();
        assert_eq!(recipes.len(), 2);
        assert!(recipes
            .iter()
            .all(|recipe| recipe.record_index.map(|index| index.value) == Some(309)));
        assert!(recipes.iter().all(|recipe| recipe.design.is_none()));
        assert_eq!(recipes[0].recipe_index, 0);
        assert_eq!(recipes[1].recipe_index, 1);

        let mut body = Vec::new();
        body.extend_from_slice(&4u32.to_le_bytes());
        body.extend_from_slice(b"2265");
        body.extend_from_slice(&3u32.to_le_bytes());
        body.extend_from_slice(&[0; 12]);
        body.extend_from_slice(&16u32.to_le_bytes());
        body.extend_from_slice(b"body_recipe_data");
        let mut recipes = Vec::new();
        crate::design::decode::body::decode_stream(&body, "Design/BulkStream.dat", &mut recipes)
            .unwrap();
        assert_eq!(recipes.len(), 1);
        assert_eq!(
            recipes[0]
                .design
                .as_ref()
                .map(|design| design.id.value.as_str()),
            Some("2265")
        );
        assert_eq!(
            recipes[0].design.as_ref().map(|design| design.id.offset),
            Some(4)
        );
        assert_eq!(
            recipes[0]
                .design
                .as_ref()
                .and_then(|design| design.selector),
            Some(
                cadmpeg_f3d_native::records::recipes::ConstructionRecipeSelector {
                    value: 3,
                    byte_offset: 8,
                }
            )
        );
    }
}
