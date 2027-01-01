// SPDX-License-Identifier: Apache-2.0
//! The state that an operation record holds in its state frame.

use super::compact::CompactIndexAtom;
use super::operation_record::OperationPayload;
use super::reference_index::{CanonicalFeatureReferenceToken, PayloadIndexToken};
use super::state_tagged_value::StateTaggedValue;
use cadmpeg_core::bytes::take_front;

/// The largest value of the small counts and kinds of a state frame.
const SMALL_MAX: u8 = 0x0f;

/// The state byte of one feature operation. The low digit is its state. The
/// high digit is `1` where the operation follows the current feature.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct OperationState(pub(crate) u8);

impl OperationState {
    fn digits(self) -> (u8, u8) {
        (self.0 >> 4, self.0 & 0x0f)
    }

    /// `None` for a state that does not tell it.
    pub(crate) fn suppressed(self) -> Option<bool> {
        match self.digits() {
            (0 | 1, 0x01 | 0x05) => Some(false),
            (0 | 1, 0x02 | 0x03) => Some(true),
            _ => None,
        }
    }

    pub(crate) fn follows_current_feature(self) -> bool {
        self.digits().0 == 1
    }

    /// Whether the construction failed or gives a warning.
    pub(crate) fn failed(self) -> bool {
        matches!(self.digits(), (0 | 1, 0x05))
    }
}

/// The state of an operation whose payload holds exactly one state frame.
pub(crate) fn operation_state(record: OperationPayload<'_>) -> Option<OperationState> {
    let payload = record.payload();
    super::unique_candidate(
        (0..payload.len()).filter_map(|start| state_frame(payload.get(start..)?)),
    )
}

struct Tokens<'a>(&'a [u8]);

impl Tokens<'_> {
    fn skip(&mut self, len: usize) -> Option<()> {
        take_front(&mut self.0, len).map(|_| ())
    }

    fn literal(&mut self, bytes: &[u8]) -> Option<()> {
        self.0.starts_with(bytes).then_some(())?;
        self.skip(bytes.len())
    }

    fn array<const N: usize>(&mut self) -> Option<[u8; N]> {
        let bytes = *self.0.first_chunk::<N>()?;
        self.skip(N)?;
        Some(bytes)
    }

    fn compact(&mut self) -> Option<()> {
        let token = CompactIndexAtom::read(self.0)?;
        self.skip(token.raw().len())
    }

    fn tagged(&mut self) -> Option<()> {
        let token = StateTaggedValue::read_at(self.0, 0)?;
        self.skip(token.raw().len())
    }

    fn feature_reference(&mut self) -> Option<CanonicalFeatureReferenceToken> {
        let token = CanonicalFeatureReferenceToken::read(self.0)?;
        self.skip(token.raw().len())?;
        Some(token)
    }

    /// A save number. The one-byte form is one more than the number.
    fn save(&mut self) -> Option<u32> {
        self.feature_reference()?.number()
    }

    fn nullable_object(&mut self) -> Option<()> {
        if self.literal(&[0xff]).is_some() {
            return Some(());
        }
        let token = PayloadIndexToken::read(self.0)?;
        self.skip(token.raw().len())
    }

    fn object(&mut self) -> Option<()> {
        if self.nullable_object().is_some() {
            return Some(());
        }
        self.feature_reference().map(|_| ())
    }
}

/// Reads the shared frame prefix and `kind, form, state` bytes.
fn read_state_body(tokens: &mut Tokens<'_>, two_objects: bool) -> Option<OperationState> {
    tokens.literal(&[0x00, 0x00])?;
    if two_objects {
        tokens.nullable_object()?;
        tokens.literal(&[0x00])?;
        tokens.nullable_object()?;
    } else {
        tokens.object()?;
    }
    tokens.compact()?;
    tokens.tagged()?;
    if tokens.literal(&[0x01]).is_none() {
        tokens.tagged()?;
    }
    let small = tokens.array::<2>()?;
    for _ in 0..3 {
        tokens.compact()?;
    }
    let [kind, form, state] = tokens.array::<3>()?;
    (matches!(kind, 0x01 | 0x03)
        && matches!(form, 0x01 | 0x02)
        && small.into_iter().all(|value| value <= SMALL_MAX))
    .then_some(OperationState(state))
}

fn read_tail_seven(bytes: &[u8]) -> Option<(u32, u32)> {
    let mut tokens = Tokens(bytes);
    let [first, second, third, fourth, fifth, sixth, groups] = tokens.array::<7>()?;
    let first_save = tokens.save()?;
    let second_save = tokens.save()?;
    ([first, second, fifth, groups]
        .into_iter()
        .all(|value| value <= SMALL_MAX)
        && third <= 1
        && fourth <= 1
        && sixth <= 1)
        .then_some((first_save, second_save))
}

fn read_tail_eight(bytes: &[u8]) -> Option<(u32, u32)> {
    let mut tokens = Tokens(bytes);
    let [first, second, third, fourth, fifth, sixth, seventh, groups] = tokens.array::<8>()?;
    let first_save = tokens.save()?;
    let second_save = tokens.save()?;
    ([first, second, sixth, seventh, groups]
        .into_iter()
        .all(|value| value <= SMALL_MAX)
        && third <= 1
        && fourth <= 1
        && fifth <= 1)
        .then_some((first_save, second_save))
}

/// Reads the single-object state frame:
/// `00 00, object, feature_number, tagged, (01 | tagged), small[2],
/// compact[3], (01 | 03), (01 | 02), state, u8[7], ordinal[2]`.
fn state_frame_single_object(bytes: &[u8]) -> Option<OperationState> {
    let mut tokens = Tokens(bytes);
    let state = read_state_body(&mut tokens, false)?;
    read_tail_seven(tokens.0)?;
    Some(state)
}

/// Reads the two-object state frame (`00 00, object, 00, object, ...`) whose
/// trailing flag lane holds seven or eight bytes before `ordinal[2]`.
/// When both tail lengths parse, exactly one must carry equal ordinals.
fn state_frame_two_objects(bytes: &[u8]) -> Option<OperationState> {
    let mut tokens = Tokens(bytes);
    let state = read_state_body(&mut tokens, true)?;
    match (read_tail_seven(tokens.0), read_tail_eight(tokens.0)) {
        (Some(_), None) | (None, Some(_)) => Some(state),
        (Some((a0, a1)), Some((b0, b1))) if (a0 == a1) != (b0 == b1) => Some(state),
        _ => None,
    }
}

fn state_frame(bytes: &[u8]) -> Option<OperationState> {
    match (
        state_frame_single_object(bytes),
        state_frame_two_objects(bytes),
    ) {
        (Some(state), None) | (None, Some(state)) => Some(state),
        _ => None,
    }
}

#[cfg(test)]
mod tests;
