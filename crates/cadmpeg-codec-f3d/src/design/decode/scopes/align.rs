// SPDX-License-Identifier: Apache-2.0
//! Decode the fixed Align prefix independently of operand interpretation.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

pub(crate) mod construction;

use crate::layout::{
    align_scope_extended_prefix as extended, align_scope_prefix as compact,
    align_scope_typed_extended_prefix as typed_extended, align_scope_typed_prefix as typed_compact,
};
use cadmpeg_core::decode::{u64_from_index, View};
use cadmpeg_f3d_native::bytes::{empty_prologue_end, local_reference_target, lp_utf16_bounded};
use cadmpeg_f3d_native::records::feature::align::{DesignAlignEnvelope, DesignAlignForm};
use cadmpeg_f3d_native::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
use cadmpeg_f3d_native::records::identity::Located;

/// The field offsets of one Align prefix.
struct Prefix {
    form: DesignAlignForm,
    /// Whether the two references state the type of their record inline.
    typed: bool,
    first: usize,
    source_code: usize,
    second: usize,
    identity_length: usize,
    tail_zero: usize,
    length: usize,
}

const PREFIXES: [Prefix; 4] = [
    Prefix {
        form: DesignAlignForm::Compact,
        typed: false,
        first: compact::FIRST_MARKER,
        source_code: compact::SOURCE_CODE,
        second: compact::SECOND_MARKER,
        identity_length: compact::IDENTITY_LENGTH,
        tail_zero: compact::TAIL_ZERO,
        length: compact::LEN,
    },
    Prefix {
        form: DesignAlignForm::Extended,
        typed: false,
        first: extended::FIRST_MARKER,
        source_code: extended::SOURCE_CODE,
        second: extended::SECOND_MARKER,
        identity_length: extended::IDENTITY_LENGTH,
        tail_zero: extended::TAIL_ZERO,
        length: extended::LEN,
    },
    Prefix {
        form: DesignAlignForm::Compact,
        typed: true,
        first: typed_compact::FIRST_REFERENCE,
        source_code: typed_compact::SOURCE_CODE,
        second: typed_compact::SECOND_REFERENCE,
        identity_length: typed_compact::IDENTITY_LENGTH,
        tail_zero: typed_compact::TAIL_ZERO,
        length: typed_compact::LEN,
    },
    Prefix {
        form: DesignAlignForm::Extended,
        typed: true,
        first: typed_extended::FIRST_REFERENCE,
        source_code: typed_extended::SOURCE_CODE,
        second: typed_extended::SECOND_REFERENCE,
        identity_length: typed_extended::IDENTITY_LENGTH,
        tail_zero: typed_extended::TAIL_ZERO,
        length: typed_extended::LEN,
    },
];

impl Prefix {
    fn holds(&self, scope: &DesignParameterScope, envelope: &DesignAlignEnvelope) -> bool {
        let offset = |at: usize| scope.byte_offset().checked_add(u64_from_index(at));
        let target = |at: usize| offset(at.checked_add(1)?);
        envelope.form == self.form
            && Some(scope.reference_count_offset()) == offset(self.length)
            && Some(envelope.first_reference.offset) == target(self.first)
            && Some(envelope.second_reference.offset) == target(self.second)
            && Some(envelope.source_code.offset) == offset(self.source_code)
    }
}

pub(crate) fn align_envelope_links_hold(
    scope: &DesignParameterScope,
    envelope: &DesignAlignEnvelope,
) -> bool {
    scope.kind() == DesignFeatureKind::Align
        && PREFIXES.iter().any(|prefix| prefix.holds(scope, envelope))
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
    let prefix = PREFIXES.iter().find(|prefix| prefix.length == length)?;
    let view = View::over_retained(bytes).child(start, start.checked_add(length)?)?;
    let frame = view.window();
    if empty_prologue_end(frame, 0)? != prefix.first
        || frame.get(prefix.tail_zero..) != Some(compact::TAIL_ZERO_VALUE.as_slice())
    {
        return None;
    }
    let identity_length = usize::try_from(compact::IDENTITY_LENGTH_VALUE).ok()?;
    let (identity, end) = lp_utf16_bounded(
        frame,
        prefix.identity_length,
        identity_length..=identity_length,
    )?;
    if identity != "00000000-0000-0000-0000-000000000000" || end != prefix.tail_zero {
        return None;
    }
    let located = |value: u32, at: usize| {
        Some(Located {
            value,
            offset: u64_from_index(start.checked_add(at)?),
        })
    };
    let reference = |at: usize| {
        let target = local_reference_target(frame, at, prefix.typed)?;
        located(target, at.checked_add(1)?)
    };
    let envelope = DesignAlignEnvelope {
        form: prefix.form,
        first_reference: reference(prefix.first)?,
        source_code: located(
            View::u32_le_at(frame, prefix.source_code)?,
            prefix.source_code,
        )?,
        second_reference: reference(prefix.second)?,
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

#[cfg(test)]
mod tests {
    use super::{align_envelope_links_hold, decode_align_envelope};
    use crate::test_support::align::{align_prefix_fixture, typed_align_prefix_fixture};
    use cadmpeg_f3d_native::records::feature::align::DesignAlignForm;

    #[test]
    fn a_prefix_with_inline_typed_references_reads_as_a_plain_one() {
        for (form, first, source_code, second) in [
            (DesignAlignForm::Compact, 22, 72, 77),
            (DesignAlignForm::Extended, 26, 76, 81),
        ] {
            let (bytes, scope) = align_prefix_fixture(form);
            let plain = decode_align_envelope(&bytes, &scope).expect("a plain prefix");
            let (bytes, scope) = typed_align_prefix_fixture(form);
            let typed = decode_align_envelope(&bytes, &scope).expect("a typed prefix");
            assert_eq!(typed.form, form);
            assert_eq!(typed.first_reference.value, plain.first_reference.value);
            assert_eq!(typed.source_code.value, plain.source_code.value);
            assert_eq!(typed.second_reference.value, plain.second_reference.value);
            assert_eq!(typed.first_reference.offset, first);
            assert_eq!(typed.source_code.offset, source_code);
            assert_eq!(typed.second_reference.offset, second);

            let mut moved = typed;
            moved.source_code.offset = plain.source_code.offset;
            assert!(!align_envelope_links_hold(&scope, &moved));
        }
    }

    #[test]
    fn a_typed_prefix_needs_two_typed_references() {
        for at in [30, 85] {
            let (mut bytes, scope) = typed_align_prefix_fixture(DesignAlignForm::Compact);
            bytes[at] = 35;
            assert!(decode_align_envelope(&bytes, &scope).is_none(), "{at}");
        }
    }
}
