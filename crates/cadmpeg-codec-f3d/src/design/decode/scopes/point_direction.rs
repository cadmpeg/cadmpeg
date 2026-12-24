// SPDX-License-Identifier: Apache-2.0
use super::parameter_scope::payload_prologue;
use super::shared_frames::{exact_indexed_header_at, rigid_transform_at};
use crate::bytes::finite_reals_at;
use crate::bytes::lp_ascii_filtered_view;
use crate::bytes::utf16::Utf16View;
use crate::bytes::Reference;
use crate::bytes::{take_reference, take_reference_lossless};
use crate::design::assembly::RigidGroupLocatorLayout;
use crate::layout::{
    assembly_locator_prefix_three as prefix_three, assembly_locator_prefix_two as prefix_two,
    assembly_wide_operand_path_locator as wide_locator,
};
use crate::loss::F3dLossCode;
use crate::metastream::{next_indexed_record_offset, IndexedRecordOffsets};
use crate::records::feature::direction_frame::{DesignDirectionFrame, DesignDirectionLocator};
use crate::records::feature::hole::DesignHoleTangentPoint;
use crate::records::feature::scope::DesignParameterScope;
use crate::records::identity::Located;
use crate::records::sketch_placement::SketchPlacementMatrix;
use cadmpeg_core::decode::{u64_from_index, DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::FiniteReal;
use std::collections::HashMap;
use std::ops::Range;

#[derive(Clone, Copy)]
pub(in crate::design::decode) enum PointDirectionBoundary {
    Indexed(usize),
    Registered(usize),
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
    /// Bytes between the complete input run and the end of the carrier.
    pub(super) tail_length: usize,
    pub(super) reference_type: Option<u32>,
    pub(super) reference_type_at: usize,
    pub(super) tangent_point_data: Option<DesignHoleTangentPoint>,
    pub(super) input_count: Option<Located<u32>>,
    pub(super) inputs: Vec<Located<Reference<&'a str, Utf16View<'a>>>>,
    pub(in crate::design::decode) inputs_complete: bool,
    /// The two nullable references after a complete input run.
    frame_references: Option<[Option<u32>; 2]>,
}

impl PointDirectionCarrier<'_> {
    pub(in crate::design::decode) fn local_inputs(
        &self,
    ) -> impl Iterator<Item = Located<u32>> + '_ {
        self.inputs.iter().filter_map(|input| {
            let (target, _) = input.value.local()?;
            (target != 0).then_some(Located {
                value: u32::try_from(target).ok()?,
                offset: input.offset.checked_add(1)?,
            })
        })
    }

    /// The frame of the position and vector of this carrier of type version
    /// `version`. `locate` gives the header offset and the registered type of a
    /// record.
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
        types: &HashMap<u64, (&str, u32)>,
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
        types: &HashMap<u64, (&str, u32)>,
    ) -> DesignDirectionFrame {
        if !current && self.references.is_none() {
            return DesignDirectionFrame::Unstated;
        }
        self.frame(bytes, current, |record| {
            Some((
                *records.offsets(record).first()?,
                *types.get(&u64::from(record))?,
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

/// What an operand-path locator states of its component: the pose in the root
/// component, or none where a wide locator names no operation table.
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
    let zero = |from: usize, to: usize| {
        record
            .get(from..to)
            .is_some_and(|run| run.iter().all(|byte| *byte == 0))
    };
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

/// The two nullable local references at `cursor`.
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
    let mut read = 0;
    for _ in 0..capacity {
        if read_reference(&mut cursor).is_none() {
            break;
        }
        read += 1;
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
    carrier.inputs_complete = u64_from_index(read) == u64::from(count)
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
    if !matches!(version, 1 | 2 | 4) {
        return None;
    }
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
    let bounding_box_index = View::u32_le_at(body, cursor)?;
    cursor = cursor.checked_add(4)?;
    let position_at = cursor;
    cursor = cursor.checked_add(24)?;
    let direction_at = cursor;
    cursor = cursor.checked_add(24)?;
    body.get(direction_at..cursor)?;
    let point_parameters_at = cursor;
    cursor = cursor.checked_add(16)?;
    let reference_type_at = cursor;
    let reference_type = View::u32_le_at(body, cursor);
    cursor = cursor.checked_add(4)?;
    let mut carrier = PointDirectionCarrier {
        bounding_box_index,
        position: finite_reals_at(body, position_at),
        position_at,
        direction: finite_reals_at(body, direction_at),
        direction_at,
        point_parameters: finite_reals_at(body, point_parameters_at),
        point_parameters_at,
        tail_length: 0,
        reference_type,
        reference_type_at,
        tangent_point_data: None,
        input_count: None,
        inputs: Vec::new(),
        inputs_complete: false,
        frame_references: None,
    };
    if matches!(boundary, PointDirectionBoundary::Indexed(_))
        && (carrier.direction.is_none()
            || carrier.position.is_none()
            || carrier.point_parameters.is_none()
            || carrier.reference_type.is_none())
    {
        return None;
    }
    let tail = (|| {
        reference_type?;
        carrier.tangent_point_data = match version {
            2 | 4 => {
                let prefix = if version == 4 {
                    let prefix = *body.get(cursor)?;
                    cursor = cursor.checked_add(1)?;
                    Some(prefix)
                } else {
                    None
                };
                let tangent_point_data_at = cursor;
                cursor = cursor.checked_add(24)?;
                body.get(tangent_point_data_at..cursor)?;
                finite_reals_at(body, tangent_point_data_at).map(|value| DesignHoleTangentPoint {
                    prefix,
                    data: Located {
                        value,
                        offset: u64_from_index(tangent_point_data_at),
                    },
                })
            }
            1 => None,
            _ => return None,
        };
        if matches!(boundary, PointDirectionBoundary::Indexed(_))
            && version != 1
            && carrier.tangent_point_data.is_none()
        {
            return None;
        }
        Some(cursor)
    })();
    Some((carrier, tail))
}
