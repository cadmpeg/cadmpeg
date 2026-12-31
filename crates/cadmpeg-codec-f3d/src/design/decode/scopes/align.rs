// SPDX-License-Identifier: Apache-2.0
//! Decode the fixed Align prefix independently of operand interpretation.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

pub(crate) mod construction;

const EXTENDED_SHIFT: usize = extended::LEN - compact::LEN;

use crate::layout::{align_scope_extended_prefix as extended, align_scope_prefix as compact};
use cadmpeg_core::decode::{u64_from_index, View};
use cadmpeg_f3d_native::bytes::empty_prologue_end;
use cadmpeg_f3d_native::bytes::lp_utf16_bounded;
use cadmpeg_f3d_native::records::feature::align::{DesignAlignEnvelope, DesignAlignForm};
use cadmpeg_f3d_native::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
use cadmpeg_f3d_native::records::identity::Located;

pub(crate) fn align_envelope_links_hold(
    scope: &DesignParameterScope,
    envelope: &DesignAlignEnvelope,
) -> bool {
    let shift = match envelope.form {
        DesignAlignForm::Compact => 0_usize,
        DesignAlignForm::Extended => EXTENDED_SHIFT,
    };
    let offset = |at: usize| {
        scope
            .byte_offset()
            .checked_add(u64_from_index(at.checked_add(shift)?))
    };
    scope.kind() == DesignFeatureKind::Align
        && Some(scope.reference_count_offset()) == offset(compact::LEN)
        && Some(envelope.first_reference.offset) == offset(compact::FIRST_REFERENCE)
        && Some(envelope.second_reference.offset) == offset(compact::SECOND_REFERENCE)
        && Some(envelope.source_code.offset) == offset(compact::SOURCE_CODE)
        && scope.reference_members().values().nth(2) == Some(&envelope.first_reference.value)
        && scope.reference_members().values().next() == Some(&envelope.second_reference.value)
        && envelope.motion.as_ref().is_none_or(|motion| {
            motion.form == cadmpeg_f3d_native::records::feature::direct_face::DesignMoveForm::Form4
                && motion.transform_record_index == envelope.first_reference.value
                && motion.transform_reference_offset
                    == envelope.first_reference.offset.checked_sub(1)
        })
        && envelope.construction.as_ref().is_none_or(|construction| {
            self::construction::align_construction_links_hold(scope, envelope, construction)
        })
}

pub(crate) fn decode_align_envelope(
    bytes: &[u8],
    scope: &DesignParameterScope,
) -> Option<DesignAlignEnvelope> {
    let start = usize::try_from(scope.byte_offset()).ok()?;
    let length = usize::try_from(
        scope
            .reference_count_offset()
            .checked_sub(scope.byte_offset())?,
    )
    .ok()?;
    let (form, shift) = if length == compact::LEN {
        (DesignAlignForm::Compact, 0_usize)
    } else if length == extended::LEN {
        (DesignAlignForm::Extended, EXTENDED_SHIFT)
    } else {
        return None;
    };
    let view = View::over_retained(bytes).child(start, start.checked_add(length)?)?;
    if empty_prologue_end(view.window(), 0)? != compact::FIRST_MARKER.checked_add(shift)? {
        return None;
    }
    let at = |offset| start.checked_add(offset)?.checked_add(shift);
    for (offset, expected) in [
        (compact::FIRST_MARKER, compact::FIRST_MARKER_VALUE),
        (compact::SECOND_MARKER, compact::SECOND_MARKER_VALUE),
    ] {
        if bytes.get(at(offset)?) != Some(&expected) {
            return None;
        }
    }
    for (offset, expected) in [
        (
            compact::FIRST_PADDING,
            compact::FIRST_PADDING_VALUE.as_slice(),
        ),
        (
            compact::SECOND_PADDING,
            compact::SECOND_PADDING_VALUE.as_slice(),
        ),
        (compact::TAIL_ZERO, compact::TAIL_ZERO_VALUE.as_slice()),
    ] {
        let offset = at(offset)?;
        if bytes.get(offset..offset.checked_add(expected.len())?) != Some(expected) {
            return None;
        }
    }
    let identity_length = usize::try_from(compact::IDENTITY_LENGTH_VALUE).ok()?;
    let (identity, end) = lp_utf16_bounded(
        bytes,
        at(compact::IDENTITY_LENGTH)?,
        identity_length..=identity_length,
    )?;
    if identity != "00000000-0000-0000-0000-000000000000" || end != at(compact::TAIL_ZERO)? {
        return None;
    }
    let read = |offset| {
        let offset = at(offset)?;
        Some(Located {
            value: View::u32_le_at(bytes, offset)?,
            offset: u64_from_index(offset),
        })
    };
    let envelope = DesignAlignEnvelope {
        form,
        first_reference: read(compact::FIRST_REFERENCE)?,
        source_code: read(compact::SOURCE_CODE)?,
        second_reference: read(compact::SECOND_REFERENCE)?,
        construction: None,
        motion: None,
    };
    align_envelope_links_hold(scope, &envelope).then_some(envelope)
}

pub(super) fn align_native_loss(
    scope: &DesignParameterScope,
    envelope: Option<&DesignAlignEnvelope>,
) -> cadmpeg_ir::report::loss::LossNote {
    let (code, reason) = match envelope {
        Some(envelope) if envelope.construction.is_some() => (
            crate::loss::F3dLossCode::AlignOperandsUnresolved,
            "typed constructor retained; operand roles and motion relation have no neutral binding",
        ),
        Some(_) => (
            crate::loss::F3dLossCode::AlignConstructionUnparsed,
            "typed prefix retained; referenced constructor has no admitted layout",
        ),
        None => (
            crate::loss::F3dLossCode::AlignEnvelopeUnparsed,
            "source envelope retained; specialized prefix has no admitted layout",
        ),
    };
    code.note(format!("Align scope {}: {reason}.", scope.id))
}
