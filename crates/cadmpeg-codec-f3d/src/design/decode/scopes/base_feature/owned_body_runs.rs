// SPDX-License-Identifier: Apache-2.0
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::{
    inline_body_reference_entry, is_body_based_on_faces, read_base_feature_entry_at,
    typed_body_run_entry, PasteNodes, TimelineBodyOwner,
};
use crate::layout::base_feature_result_body_entry as fixed_row;
use crate::layout::base_feature_result_body_prefix as prefix;
use crate::layout::timeline_owned_base_feature_face_body_prefix as face_prefix;
use crate::layout::timeline_owned_base_feature_face_body_tail as face_tail;
use crate::layout::timeline_owned_base_feature_typed_body_entry as typed_row;
use cadmpeg_core::decode::{u64_from_index, DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_f3d_native::bytes::property_block::PropertyBlock;
use cadmpeg_f3d_native::bytes::{take_reference, zeros_in, TYPED_LOCAL_REFERENCE_LEN};
use cadmpeg_f3d_native::records::feature::base_feature::DesignBaseFeatureEntry;
use cadmpeg_f3d_native::records::feature::scope::{DesignFeatureKind, DesignParameterScope};

#[derive(Clone, Copy, PartialEq, Eq)]
enum BodyRunForm {
    Fixed15,
    Inline51,
    Typed55,
}

pub(super) struct OwnedBodyRuns {
    pub(super) parameter_bodies: Vec<DesignBaseFeatureEntry<u64>>,
    pub(super) bodies: Vec<DesignBaseFeatureEntry<u64>>,
    pub(super) end: usize,
    pub(super) typed: bool,
}

pub(super) fn decode(
    ctx: &DecodeContext<'_>,
    stream: View<'_>,
    scope: &DesignParameterScope,
    owner: TimelineBodyOwner,
) -> Result<Option<OwnedBodyRuns>, CodecError> {
    let Some(rows) = frame(stream, scope, owner.body_count) else {
        return Ok(None);
    };
    let try_form = |form: BodyRunForm| -> Result<Option<OwnedBodyRuns>, CodecError> {
        let width = match form {
            BodyRunForm::Typed55 => typed_row::LEN,
            BodyRunForm::Inline51 => TYPED_LOCAL_REFERENCE_LEN,
            BodyRunForm::Fixed15 => fixed_row::LEN,
        };
        let Some(double_width) = 2_usize.checked_mul(width) else {
            return Ok(None);
        };
        let Some(count) = rows.counted(u64_from_index(owner.body_count), double_width) else {
            return Ok(None);
        };
        let mut cursor = 0_usize;
        let mut run = || -> Result<Option<Vec<DesignBaseFeatureEntry<u64>>>, CodecError> {
            let mut entries = ctx.alloc_filled_bounded(
                count,
                DesignBaseFeatureEntry {
                    value: 0,
                    offset: 0,
                    field: [0; 6],
                },
                "decode F3D timeline-owned Base Feature body run",
            )?;
            for entry in &mut entries {
                let decoded = match form {
                    BodyRunForm::Typed55 => typed_body_run_entry(rows.window(), &mut cursor),
                    BodyRunForm::Inline51 => {
                        inline_body_reference_entry(rows.window(), &mut cursor)
                    }
                    BodyRunForm::Fixed15 => read_base_feature_entry_at(rows.window(), &mut cursor),
                };
                let Some(mut decoded) = decoded else {
                    return Ok(None);
                };
                let Some(offset) = decoded.offset.checked_add(u64_from_index(rows.position()))
                else {
                    return Ok(None);
                };
                decoded.offset = offset;
                *entry = decoded;
            }
            Ok(Some(entries))
        };
        let Some(parameter_bodies) = run()? else {
            return Ok(None);
        };
        let Some(bodies) = run()? else {
            return Ok(None);
        };
        let Some(end) = rows.position().checked_add(cursor) else {
            return Ok(None);
        };
        Ok(Some(OwnedBodyRuns {
            parameter_bodies,
            bodies,
            end,
            typed: form != BodyRunForm::Fixed15,
        }))
    };
    if owner.paired && owner.body_count > 0 {
        if let Some(runs) = try_form(BodyRunForm::Typed55)? {
            return Ok(Some(runs));
        }
    }
    if owner.body_count > 0 {
        if let Some(runs) = try_form(BodyRunForm::Inline51)? {
            return Ok(Some(runs));
        }
    }
    try_form(BodyRunForm::Fixed15)
}

fn local_entry(bytes: &[u8], cursor: &mut usize) -> Option<DesignBaseFeatureEntry<u64>> {
    let offset = u64::try_from(cursor.checked_add(1)?).ok()?;
    let (value, _) = take_reference(bytes, cursor)?.into_local()?;
    Some(DesignBaseFeatureEntry {
        value,
        offset,
        field: [0; 6],
    })
}

/// Read the scope of a body-to-component object whose one body is based on
/// faces. It stores no body runs: it names the parameter body, and the browser
/// node of the result body.
pub(super) fn from_faces(
    stream: View<'_>,
    scope: &DesignParameterScope,
    owner: TimelineBodyOwner,
    nodes: &PasteNodes,
) -> Option<OwnedBodyRuns> {
    if owner.pastes || owner.body_count != 1 || scope.kind() != DesignFeatureKind::BaseFeature {
        return None;
    }
    let start = usize::try_from(scope.byte_offset()).ok()?;
    let references = usize::try_from(scope.reference_count_offset()).ok()?;
    let bytes = stream.window().get(..references)?;
    let block = start.checked_add(face_prefix::PROPERTY_PRESENCE)?;
    if !zeros_in(bytes, start.checked_add(face_prefix::ZERO_RUN_9)?..block)
        || !is_body_based_on_faces(bytes, block)
    {
        return None;
    }
    let tail = PropertyBlock::read(bytes, block)?.end();
    let marker = tail.checked_add(face_tail::COUNT_MARKER)?;
    if !zeros_in(bytes, tail..marker)
        || bytes.get(marker) != Some(&face_tail::COUNT_MARKER_VALUE)
        || View::u32_le_at(bytes, tail.checked_add(face_tail::BODY_COUNT)?)?
            != face_tail::BODY_COUNT_VALUE
    {
        return None;
    }
    let mut cursor = tail.checked_add(face_tail::PARAMETER_BODY_REFERENCE)?;
    let parameter_body = local_entry(bytes, &mut cursor)?;
    if bytes.get(cursor) != Some(&0) {
        return None;
    }
    cursor = cursor.checked_add(1)?;
    let result = local_entry(bytes, &mut cursor)?;
    let result_members = scope.reference_members().values().copied().map(u64::from);
    let count = cursor.checked_add(size_of::<u32>())?;
    if !result_members.eq([result.value])
        || !zeros_in(bytes, cursor..count)
        || View::u32_le_at(bytes, count)? != face_tail::NODE_COUNT_VALUE
    {
        return None;
    }
    cursor = count.checked_add(size_of::<u32>())?;
    let node = local_entry(bytes, &mut cursor)?;
    let placed = nodes.placed.get(&node.value)?;
    if placed.scope != u64::from(scope.record_index) {
        return None;
    }
    Some(OwnedBodyRuns {
        parameter_bodies: vec![parameter_body],
        bodies: vec![DesignBaseFeatureEntry {
            value: placed.body,
            ..node
        }],
        end: cursor,
        typed: false,
    })
}

fn frame<'a>(
    stream: View<'a>,
    scope: &DesignParameterScope,
    body_count: usize,
) -> Option<View<'a>> {
    if scope.kind() != DesignFeatureKind::BaseFeature {
        return None;
    }
    let start = usize::try_from(scope.byte_offset()).ok()?;
    let paired = usize::try_from(scope.paired_byte_offset()).ok()?;
    let references = usize::try_from(scope.reference_count_offset()).ok()?;
    let mut frame = stream.child(start, paired)?.child(start, references)?;
    frame.skip(prefix::ZERO_RUN_8)?;
    if frame.take(prefix::BODY_COUNT_MARKER.checked_sub(prefix::ZERO_RUN_8)?)? != [0; 8]
        || frame.u8()? != 1
        || usize::try_from(frame.u32_le()?).ok()? != body_count.checked_mul(2)?
    {
        return None;
    }
    frame.child(frame.position(), references)
}
