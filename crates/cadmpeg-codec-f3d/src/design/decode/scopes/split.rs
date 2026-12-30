// SPDX-License-Identifier: Apache-2.0
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::shared_frames::marked_record_reference;
use crate::layout::{split_body_extension as extension, split_body_scope_prefix as prefix};
use crate::loss::F3dLossCode;
use cadmpeg_core::decode::{u64_from_index, View};
use cadmpeg_f3d_native::bytes::property_block::PropertyBlock;
use cadmpeg_f3d_native::records::feature::scope::{DesignParameterScope, DesignScopePayloadMut};
use cadmpeg_f3d_native::records::identity::Located;
use cadmpeg_ir::report::loss::LossNote;

pub(super) fn decode_split_tool_extension(
    bytes: &[u8],
    scope: &mut DesignParameterScope,
    losses: &mut Vec<LossNote>,
) {
    let start = scope.byte_offset();
    let end = scope.reference_count_offset();
    let DesignScopePayloadMut::Split(payload) = scope.payload_mut() else {
        return;
    };
    let extension = read_extension(bytes, start, end);
    payload.extend_tool = extension;
    if extension.is_none() {
        losses.push(
            F3dLossCode::FeatureSplitToolExtensionUnresolved.note(format!(
                "Split scope {} has no admitted splitting-tool extension control.",
                scope.id
            )),
        );
    }
}

fn read_extension(bytes: &[u8], start: u64, end: u64) -> Option<Located<bool>> {
    let frame = bytes.get(usize::try_from(start).ok()?..usize::try_from(end).ok()?)?;
    let mut view = View::over_retained(frame);
    view.seek(prefix::ZERO_RUN)?;
    if view.take(const { prefix::LEADING_BLOCK_PRESENCE - prefix::ZERO_RUN })? != [0; 8]
        || view.u8()? != prefix::LEADING_BLOCK_PRESENCE_VALUE
    {
        return None;
    }
    let after_properties =
        PropertyBlock::read(frame, const { prefix::LEADING_BLOCK_PRESENCE + 1 })?.end();
    let at = after_properties.checked_add(extension::EXTEND_TOOL)?;
    view.seek(at)?;
    let value = match view.u8()? {
        0 => false,
        1 => true,
        _ => return None,
    };
    let word = View::u32_le_at(
        frame,
        after_properties.checked_add(extension::FOLLOWING_WORD)?,
    )?;
    if word != extension::FOLLOWING_WORD_VALUE {
        return None;
    }
    let reference = after_properties.checked_add(extension::LEN)?;
    match frame.get(reference)? {
        0 => {}
        1 if marked_record_reference(frame, reference).is_some_and(|target| target != 0) => {}
        _ => return None,
    }
    let offset = start.checked_add(u64_from_index(at))?;
    Some(Located { value, offset })
}
