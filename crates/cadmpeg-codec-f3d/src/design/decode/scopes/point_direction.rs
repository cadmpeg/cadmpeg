// SPDX-License-Identifier: Apache-2.0

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::parameter_scope::payload_prologue;
use super::shared_frames::{exact_indexed_header_at, rigid_transform_at};
use crate::design::assembly::RigidGroupLocatorLayout;
use crate::design::decode::meta::StreamTypes;
use crate::design::decode::operands::entity_selections::sole_identity_selection;
use crate::layout::{
    assembly_locator_prefix_three as prefix_three, assembly_locator_prefix_two as prefix_two,
    assembly_wide_operand_path_locator as wide_locator,
};
use crate::loss::F3dLossCode;
use crate::metastream::{next_indexed_record_offset, IndexedRecordOffsets};
use cadmpeg_core::decode::{u64_from_index, DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_f3d_native::bytes::finite_reals_at;
use cadmpeg_f3d_native::bytes::lp_ascii_filtered_view;
use cadmpeg_f3d_native::bytes::utf16::Utf16View;
use cadmpeg_f3d_native::bytes::zeros_in;
use cadmpeg_f3d_native::bytes::Reference;
use cadmpeg_f3d_native::bytes::{take_reference, take_reference_lossless};
use cadmpeg_f3d_native::records::feature::direction_frame::{
    DesignDirectionFrame, DesignDirectionLocator,
};
use cadmpeg_f3d_native::records::feature::hole::DesignHoleTangentPoint;
use cadmpeg_f3d_native::records::feature::scope::{
    DesignParameterScope, DesignWorkPlaneInputSelection,
};
use cadmpeg_f3d_native::records::feature::work_geometry::PointDirectionVersion;
use cadmpeg_f3d_native::records::identity::Located;
use cadmpeg_f3d_native::records::sketch_placement::SketchPlacementMatrix;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::FiniteReal;
use std::ops::Range;

#[derive(Clone, Copy)]
pub(in crate::design::decode) enum PointDirectionBoundary {
    Indexed(usize),
    Registered(usize),
}

#[derive(Clone, Copy)]
pub(super) enum PointDirectionMember {
    /// u32.
    BoundingBoxIndex,
    /// Three f64.
    Position,
    /// Three f64.
    Direction,
    /// Two f64.
    Parameters,
    /// u32.
    ReferenceType,
    /// u8.
    TangentPrefix,
    /// Three f64.
    Tangent,
}

/// The members of a point-direction record after its prologue in stored order.
/// The counted inputs follow them.
pub(super) fn point_direction_members(
    version: PointDirectionVersion,
) -> impl Iterator<Item = PointDirectionMember> {
    use PointDirectionMember as Member;
    [
        Member::BoundingBoxIndex,
        Member::Position,
        Member::Direction,
        Member::Parameters,
        Member::ReferenceType,
        Member::TangentPrefix,
        Member::Tangent,
    ]
    .into_iter()
    .filter(move |member| match member {
        Member::TangentPrefix => version.tangent_prefix,
        Member::Tangent => version.tangent,
        _ => true,
    })
}

#[derive(Debug, Clone, PartialEq)]
pub(in crate::design::decode) struct PointDirectionCarrier<'a> {
    pub(super) bounding_box_index: u32,
    pub(in crate::design::decode) position: Option<[FiniteReal; 3]>,
    pub(super) position_at: usize,
    pub(in crate::design::decode) direction: Option<[FiniteReal; 3]>,
    pub(super) direction_at: usize,
    pub(super) point_parameters: Option<[FiniteReal; 2]>,
    pub(super) point_parameters_at: usize,
    pub(super) tail_length: usize,
    pub(super) reference_type: Option<u32>,
    pub(super) reference_type_at: usize,
    pub(super) tangent_point_data: Option<DesignHoleTangentPoint>,
    pub(super) input_count: Option<Located<u32>>,
    pub(in crate::design::decode) inputs: Vec<Located<Reference<&'a str, Utf16View<'a>>>>,
    pub(in crate::design::decode) inputs_complete: bool,
    frame_references: Option<[Option<u32>; 2]>,
}

impl PointDirectionCarrier<'_> {
    pub(in crate::design::decode) fn local_inputs(
        &self,
    ) -> impl Iterator<Item = Result<Located<u32>, CodecError>> + '_ {
        self.inputs.iter().filter_map(|input| {
            let (target, _) = input.value.local()?;
            if target == 0 {
                return None;
            }
            let value = u32::try_from(target).ok()?;
            Some(
                input
                    .offset
                    .checked_add(1)
                    .map(|offset| Located { value, offset })
                    .ok_or_else(|| CodecError::malformed("point-direction input offset overflow")),
            )
        })
    }

    /// [`Self::frame`] with the locators in `records` of the stream that `types` registers.
    pub(super) fn stream_frame(
        &self,
        bytes: &[u8],
        version: u32,
        records: &IndexedRecordOffsets,
        types: &StreamTypes<'_>,
    ) -> DesignDirectionFrame {
        self.frame(bytes, version, |record| {
            Some((
                sole_start(bytes, records, record)?,
                types.get(u64::from(record))?,
            ))
        })
    }

    pub(super) fn frame<'t>(
        &self,
        bytes: &[u8],
        version: u32,
        locate: impl Fn(u32) -> Option<(usize, (&'t str, u32))>,
    ) -> DesignDirectionFrame {
        self.tail().frame(bytes, version == 4, locate)
    }

    /// [`Self::frame`] of the carrier of a Hole or a Work Axis: a tail of an
    /// older type version without the two references states no locators.
    pub(super) fn placement_frame(
        &self,
        bytes: &[u8],
        version: u32,
        records: &IndexedRecordOffsets,
        types: &crate::design::decode::meta::StreamTypes<'_>,
    ) -> DesignDirectionFrame {
        self.tail()
            .placement_frame(bytes, version == 4, records, types)
    }

    fn tail(&self) -> FrameTail {
        FrameTail {
            length: self.tail_length,
            references: self.frame_references,
        }
    }
}

/// The bytes of a point-direction or point-data record after its input run.
pub(super) struct FrameTail {
    length: usize,
    /// The two nullable references that the bytes start with.
    references: Option<[Option<u32>; 2]>,
}

impl FrameTail {
    pub(super) fn read(bytes: &[u8], tail: &Range<usize>) -> Self {
        Self {
            length: tail.len(),
            references: bytes
                .get(..tail.end)
                .and_then(|record| frame_references(record, tail.start)),
        }
    }

    /// The frame of the numbers of the record, where `current` is false for an
    /// older type version. A tail of an older version without the two references
    /// states no locators.
    pub(super) fn placement_frame(
        &self,
        bytes: &[u8],
        current: bool,
        records: &IndexedRecordOffsets,
        types: &crate::design::decode::meta::StreamTypes<'_>,
    ) -> DesignDirectionFrame {
        if !current && self.references.is_none() {
            return DesignDirectionFrame::Unstated;
        }
        self.frame(bytes, current, |record| {
            Some((
                sole_start(bytes, records, record)?,
                types.get(u64::from(record))?,
            ))
        })
    }

    fn frame<'t>(
        &self,
        bytes: &[u8],
        current: bool,
        locate: impl Fn(u32) -> Option<(usize, (&'t str, u32))>,
    ) -> DesignDirectionFrame {
        let read = |record_index| {
            let (start, registered) = locate(record_index)?;
            locator_at(bytes, start, record_index, registered)
        };
        let frame = || {
            let (owner, source) = match self.references? {
                [None, None] => return Some(DesignDirectionFrame::Owner),
                [Some(owner), Some(source)] => (owner, source),
                _ => return None,
            };
            let (owner_frame, source_frame) = (read(owner)?, read(source)?);
            let assumed = !current || owner_frame.assumed || source_frame.assumed;
            let source_pose = source_frame.pose?;
            let Some(owner_pose) = owner_frame.pose else {
                return (!assumed).then_some(DesignDirectionFrame::Unplaced { owner, source });
            };
            Some(DesignDirectionFrame::Located {
                owner: Box::new(DesignDirectionLocator {
                    record_index: owner,
                    pose: owner_pose,
                }),
                source: Box::new(DesignDirectionLocator {
                    record_index: source,
                    pose: source_pose,
                }),
                assumed,
            })
        };
        if self.length == 0 {
            return DesignDirectionFrame::Unstated;
        }
        frame().unwrap_or(DesignDirectionFrame::Unread)
    }
}

/// The start of the one frame of `record`. The paired header that closes a
/// frame has another class tag than its primary header, so a second header with
/// the same tag starts a second frame.
pub(super) fn sole_start(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    record: u32,
) -> Option<usize> {
    let tag = |at: usize| bytes.get(at.checked_add(4)?..at.checked_add(7)?);
    match records.offsets(record) {
        [start] => Some(*start),
        [start, paired] if tag(*start) != tag(*paired) => Some(*start),
        _ => None,
    }
}

/// The entity that the one frame of `selector` selects.
pub(super) fn selector_identity(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    selector: u32,
) -> Option<DesignWorkPlaneInputSelection> {
    sole_identity_selection(bytes, selector, sole_start(bytes, records, selector)?)
}

struct LocatorFrame {
    pose: Option<SketchPlacementMatrix>,
    /// The locator is not a wide version-5 locator, or it stores a pose without
    /// an operation table.
    assumed: bool,
}

fn locator_at(
    bytes: &[u8],
    start: usize,
    record_index: u32,
    registered: (&str, u32),
) -> Option<LocatorFrame> {
    exact_indexed_header_at(bytes, start, record_index)?;
    let end = next_indexed_record_offset(bytes, start.checked_add(1)?)?;
    let record = bytes.get(start..end)?;
    let layout = RigidGroupLocatorLayout::admit_assemble(Some(registered), record.len())?;
    let zero = |from, to| zeros_in(record, from..to);
    let prefix = if layout.wide {
        zero(wide_locator::ZERO_RUN_28, wide_locator::PREFIX_WORD)
            && matches!(
                View::u32_le_at(record, wide_locator::PREFIX_WORD)?,
                prefix_two::WORD_VALUE | prefix_three::WORD_VALUE
            )
            && zero(wide_locator::ZERO_RUN_13, layout.construction_reference)
    } else {
        zero(wide_locator::ZERO_RUN_28, layout.construction_reference)
    };
    if !prefix
        || record.get(layout.construction_reference) != Some(&u8::from(!layout.null_construction))
        || record.get(layout.identity_flag) != Some(&u8::from(layout.transform.is_none()))
    {
        return None;
    }
    let pose = match (layout.null_construction, layout.transform) {
        (true, None) if layout.wide => None,
        (true, None) => return None,
        (false, None) => Some(SketchPlacementMatrix::IDENTITY),
        (_, Some(transform)) => Some(rigid_transform_at(record, transform)?),
    };
    Some(LocatorFrame {
        pose,
        assumed: !layout.wide || (layout.null_construction && pose.is_some()),
    })
}

fn frame_references(bytes: &[u8], mut cursor: usize) -> Option<[Option<u32>; 2]> {
    let mut next = || {
        let reference = take_reference(bytes, &mut cursor)?;
        if matches!(reference, Reference::Null) {
            return Some(None);
        }
        let (target, _) = reference.local()?;
        let target = u32::try_from(target).ok().filter(|target| *target != 0)?;
        Some(Some(target))
    };
    Some([next()?, next()?])
}

pub(super) fn point_direction_input_loss(
    scope: &DesignParameterScope,
    carrier_record_index: u32,
    omitted_inputs: usize,
) -> Option<LossNote> {
    (omitted_inputs != 0).then(|| {
        F3dLossCode::FeaturePointDirectionInputsUnrepresented.note(format!(
            "{} scope {} carrier {carrier_record_index} has {omitted_inputs} input slots without a nonzero local u32 target.",
            scope.kind(),
            scope.id,
        ))
    })
}

/// Resolve a uniquely indexed, complete, single-local-input point-direction
/// carrier whose type row satisfies `accepts(type_guid, version)`.
pub(in crate::design::decode) fn indexed_single_input_carrier<'a>(
    ctx: &DecodeContext<'_>,
    bytes: &'a [u8],
    records: &IndexedRecordOffsets,
    types: &StreamTypes<'_>,
    carrier: u32,
    accepts: impl FnOnce(&str, u32) -> bool,
) -> Result<Option<(PointDirectionCarrier<'a>, u32, u32)>, CodecError> {
    let Some((guid, version)) = types.get(u64::from(carrier)) else {
        return Ok(None);
    };
    if !accepts(guid, version) {
        return Ok(None);
    }
    let mut frames = records.frames(carrier);
    let (Some((start, end)), None) = (frames.next(), frames.next()) else {
        return Ok(None);
    };
    let Some(decoded) = point_direction_carrier_at(
        ctx,
        bytes,
        start,
        PointDirectionBoundary::Indexed(end),
        carrier,
        version,
    )?
    else {
        return Ok(None);
    };
    let [input] = decoded.inputs.as_slice() else {
        return Ok(None);
    };
    let Some(target) = input
        .value
        .local()
        .filter(|_| decoded.inputs_complete)
        .and_then(|(target, _)| u32::try_from(target).ok())
    else {
        return Ok(None);
    };
    Ok(Some((decoded, version, target)))
}

pub(in crate::design::decode) fn point_direction_carrier_at<'a>(
    ctx: &DecodeContext<'_>,
    bytes: &'a [u8],
    start: usize,
    boundary: PointDirectionBoundary,
    record_index: u32,
    version: u32,
) -> Result<Option<PointDirectionCarrier<'a>>, CodecError> {
    let Some((mut carrier, input_at)) =
        point_direction_prefix_at(bytes, start, boundary, record_index, version)
    else {
        return Ok(None);
    };
    let Some(mut cursor) = input_at else {
        return Ok(Some(carrier));
    };
    let paired_at = match boundary {
        PointDirectionBoundary::Indexed(at) | PointDirectionBoundary::Registered(at) => at,
    };
    let Some(body) = bytes.get(..paired_at) else {
        return Ok(Some(carrier));
    };
    let Some(count) = View::u32_le_at(body, cursor) else {
        return Ok(Some(carrier));
    };
    carrier.input_count = Some(Located {
        value: count,
        offset: u64_from_index(cursor),
    });
    let Some(after_count) = cursor.checked_add(4) else {
        return Ok(Some(carrier));
    };
    cursor = after_count;
    let Some(remaining) = body.get(cursor..) else {
        return Ok(Some(carrier));
    };
    let admitted = u64::from(count).min(u64_from_index(remaining.len()));
    let Some(bounded) = View::over_retained(remaining).counted(admitted, 1) else {
        return Ok(Some(carrier));
    };
    let capacity = bounded.get();
    let read_reference = |cursor: &mut usize| match boundary {
        PointDirectionBoundary::Registered(_) => take_reference_lossless(body, cursor),
        PointDirectionBoundary::Indexed(_) => take_reference(body, cursor),
    };
    let mut read = 0_usize;
    for _ in 0..capacity {
        if read_reference(&mut cursor).is_none() {
            break;
        }
        read = read
            .checked_add(1)
            .ok_or_else(|| CodecError::malformed("point-direction input count overflow"))?;
    }
    let mut inputs = ctx.alloc_filled(
        read,
        Located {
            value: Reference::Null,
            offset: 0,
        },
        "point-direction inputs",
    )?;
    let mut retained_cursor = after_count;
    for slot in &mut inputs {
        let reference_at = retained_cursor;
        let value = read_reference(&mut retained_cursor).ok_or_else(|| {
            CodecError::Malformed("point-direction reference prefix changed while reading".into())
        })?;
        *slot = Located {
            value,
            offset: u64_from_index(reference_at),
        };
    }
    carrier.inputs_complete = count != 0
        && u64_from_index(read) == u64::from(count)
        && (cursor == paired_at || next_indexed_record_offset(bytes, cursor) == Some(paired_at));
    if carrier.inputs_complete {
        let Some(tail_length) = paired_at.checked_sub(cursor) else {
            return Ok(None);
        };
        carrier.tail_length = tail_length;
        carrier.frame_references = frame_references(body, cursor);
    }
    carrier.inputs = inputs;
    Ok(Some(carrier))
}

fn point_direction_prefix_at(
    bytes: &[u8],
    start: usize,
    boundary: PointDirectionBoundary,
    record_index: u32,
    version: u32,
) -> Option<(PointDirectionCarrier<'_>, Option<usize>)> {
    let version = PointDirectionVersion::new(version)?;
    let paired_at = match boundary {
        PointDirectionBoundary::Indexed(at) | PointDirectionBoundary::Registered(at) => at,
    };
    let (_, after_tag) = lp_ascii_filtered_view(bytes, start, 3..=3, u8::is_ascii_digit)?;
    if after_tag != start.checked_add(7)? || View::u32_le_at(bytes, after_tag) != Some(record_index)
    {
        return None;
    }
    let name_at = after_tag.checked_add(8)?;
    let name_length = usize::try_from(View::u32_le_at(bytes, name_at)?).ok()?;
    if name_length > 256 {
        return None;
    }
    let payload_at = name_at.checked_add(4)?.checked_add(name_length)?;
    if !bytes
        .get(name_at.checked_add(4)?..payload_at)?
        .iter()
        .all(u8::is_ascii_graphic)
    {
        return None;
    }
    let body = bytes.get(..paired_at)?;
    if matches!(boundary, PointDirectionBoundary::Registered(_)) && body.get(payload_at) != Some(&0)
    {
        return None;
    }
    let mut cursor = payload_prologue(body, payload_at, paired_at)?;
    let mut carrier = PointDirectionCarrier {
        bounding_box_index: 0,
        position: None,
        position_at: cursor,
        direction: None,
        direction_at: cursor,
        point_parameters: None,
        point_parameters_at: cursor,
        tail_length: 0,
        reference_type: None,
        reference_type_at: cursor,
        tangent_point_data: None,
        input_count: None,
        inputs: Vec::new(),
        inputs_complete: false,
        frame_references: None,
    };
    let exact = matches!(boundary, PointDirectionBoundary::Indexed(_));
    let mut tangent_prefix = None;
    let mut readable = true;
    for member in point_direction_members(version) {
        let at = cursor;
        cursor = at.checked_add(match member {
            PointDirectionMember::BoundingBoxIndex => {
                carrier.bounding_box_index = View::u32_le_at(body, at)?;
                4
            }
            PointDirectionMember::Position => {
                (carrier.position, carrier.position_at) = (finite_reals_at(body, at), at);
                24
            }
            PointDirectionMember::Direction => {
                body.get(at..at.checked_add(24)?)?;
                (carrier.direction, carrier.direction_at) = (finite_reals_at(body, at), at);
                24
            }
            PointDirectionMember::Parameters => {
                (carrier.point_parameters, carrier.point_parameters_at) =
                    (finite_reals_at(body, at), at);
                16
            }
            PointDirectionMember::ReferenceType => {
                (carrier.reference_type, carrier.reference_type_at) =
                    (View::u32_le_at(body, at), at);
                readable = carrier.reference_type.is_some();
                4
            }
            PointDirectionMember::TangentPrefix => {
                tangent_prefix = body.get(at).copied();
                1
            }
            PointDirectionMember::Tangent => {
                readable &= at.checked_add(24).is_some_and(|end| end <= body.len());
                carrier.tangent_point_data =
                    finite_reals_at(body, at).filter(|_| readable).map(|value| {
                        DesignHoleTangentPoint {
                            prefix: tangent_prefix,
                            data: Located {
                                value,
                                offset: u64_from_index(at),
                            },
                        }
                    });
                readable &= !exact || carrier.tangent_point_data.is_some();
                24
            }
        })?;
    }
    if exact
        && (carrier.direction.is_none()
            || carrier.position.is_none()
            || carrier.point_parameters.is_none()
            || carrier.reference_type.is_none())
    {
        return None;
    }
    let tail = readable.then_some(cursor);
    Some((carrier, tail))
}
