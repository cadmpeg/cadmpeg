// SPDX-License-Identifier: Apache-2.0
//! The closing fields of a timeline item (f3d.md §3.1, "Feature item tail"),
//! from the slot after the tracked-results reference on.

use cadmpeg_core::decode::{u64_from_index, View};
use cadmpeg_f3d_native::bytes::take_reference;
use cadmpeg_f3d_native::records::feature::scope_layout::OptionalTailReference;
use cadmpeg_f3d_native::records::identity::Located;

use super::LOCAL_REFERENCE_LEN;
use crate::design::decode::scopes::parameter_scope::tail_label;
use crate::layout::named_parameter_scope_tail as tail;

const EPOCH: usize = tail::EVALUATION_DURATION - tail::EVALUATION_EPOCH;

/// The offset of the count of associated references, which follows the family
/// ordinal, a zero word and the custom label.
pub(in crate::design::decode) fn associated_count_at(
    bytes: &[u8],
    kind_end: usize,
) -> Option<usize> {
    if let Some((_, label_end)) = tail_label(bytes, kind_end) {
        return kind_end.checked_add(label_end);
    }
    let word = |field: usize| View::u32_le_at(bytes, kind_end.checked_add(field)?);
    (word(0)? != 0 && word(tail::ZERO_WORD)? == 0 && word(tail::LABEL_LENGTH)? == 0)
        .then(|| kind_end.checked_add(tail::ASSOCIATED_COUNT))?
}

#[derive(Clone, Copy)]
pub(in crate::design::decode) struct ClosingForm {
    pub(in crate::design::decode) slot: OptionalTailReference,
    pub(in crate::design::decode) second_epoch: bool,
    /// Whether byte `1` precedes the two flags.
    pub(in crate::design::decode) marked: bool,
}

#[derive(Clone, Copy)]
pub(in crate::design::decode) struct TailReference<'a> {
    pub(in crate::design::decode) record: Located<u32>,
    pub(in crate::design::decode) inline_type: Option<&'a str>,
}

pub(in crate::design::decode) struct Closing<'a> {
    pub(in crate::design::decode) middle: Option<TailReference<'a>>,
    pub(in crate::design::decode) preceding: usize,
    pub(in crate::design::decode) companion: TailReference<'a>,
    pub(in crate::design::decode) flags: usize,
    pub(in crate::design::decode) timestamps: TailReference<'a>,
    end: usize,
}

impl ClosingForm {
    pub(in crate::design::decode) fn all() -> impl Iterator<Item = Self> {
        OptionalTailReference::ALL
            .into_iter()
            .map(|slot| (slot, true))
            .chain([(OptionalTailReference::Absent, false)])
            .flat_map(|(slot, second_epoch)| {
                [true, false].map(|marked| Self {
                    slot,
                    second_epoch,
                    marked,
                })
            })
    }

    /// The length up to the timestamp reference and with it, when each
    /// reference has length `ref_len` bytes.
    pub(super) fn length(self, ref_len: usize) -> usize {
        let middle = match self.slot {
            OptionalTailReference::Present => ref_len,
            OptionalTailReference::Null => 1,
            OptionalTailReference::Absent => 0,
        };
        middle + tail::SECOND_REFERENCE
            - tail::PREVIOUS_HISTORY_STATE_ID
            - if self.second_epoch { 0 } else { EPOCH }
            + usize::from(self.marked)
            + 2
            + 2 * ref_len
    }

    pub(in crate::design::decode) fn read(
        self,
        bytes: &[u8],
        slot_at: usize,
    ) -> Option<Closing<'_>> {
        let mut at = slot_at;
        let middle = match self.slot {
            OptionalTailReference::Absent => None,
            OptionalTailReference::Null => {
                (bytes.get(at) == Some(&0)).then_some(())?;
                at += 1;
                None
            }
            OptionalTailReference::Present => Some(reference(bytes, &mut at)?),
        };
        let preceding = at;
        let duration =
            at.checked_add(tail::EVALUATION_DURATION - tail::PREVIOUS_HISTORY_STATE_ID)?;
        View::f64_le_at(bytes, duration).filter(|value| value.is_finite())?;
        at = duration + tail::SECOND_EVALUATION_EPOCH - tail::EVALUATION_DURATION;
        if self.second_epoch {
            at += EPOCH;
        }
        let companion = reference(bytes, &mut at)?;
        if self.marked {
            (bytes.get(at) == Some(&1)).then_some(())?;
            at += 1;
        }
        let flags = at;
        at += 2;
        bytes
            .get(flags..at)?
            .iter()
            .all(|flag| *flag <= 1)
            .then_some(())?;
        let timestamps = reference(bytes, &mut at)?;
        Some(Closing {
            middle,
            preceding,
            companion,
            flags,
            timestamps,
            end: at,
        })
    }
}

impl<'a> Closing<'a> {
    /// The optional reference of the item to itself. It is an error when it
    /// and a zero byte do not end the bytes.
    pub(in crate::design::decode) fn own(
        &self,
        bytes: &'a [u8],
    ) -> Result<Option<TailReference<'a>>, ()> {
        let mut at = self.end;
        let own = if bytes.get(at) == Some(&0) {
            at += 1;
            None
        } else {
            Some(reference(bytes, &mut at).ok_or(())?)
        };
        (bytes.get(at..) == Some(&[0])).then_some(own).ok_or(())
    }
}

pub(in crate::design::decode) fn reference<'a>(
    bytes: &'a [u8],
    at: &mut usize,
) -> Option<TailReference<'a>> {
    let offset = u64_from_index(at.checked_add(1)?);
    let (target, inline_type) = take_reference(bytes, at)?.into_local()?;
    let value = u32::try_from(target).ok().filter(|value| *value != 0)?;
    Some(TailReference {
        record: Located { value, offset },
        inline_type,
    })
}
