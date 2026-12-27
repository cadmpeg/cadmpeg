// SPDX-License-Identifier: Apache-2.0
//! The state that an operation record holds in its state frame.

use super::compact::CompactIndexAtom;
use super::operation_record::OperationPayload;
use super::reference_index::{CanonicalFeatureReferenceToken, PayloadIndexToken};
use super::state_tagged_value::StateTaggedValue;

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
    let mut frames = (0..payload.len()).filter_map(|start| state_frame(payload.get(start..)?));
    let state = frames.next()?;
    frames.next().is_none().then_some(state)
}

struct Tokens<'a>(&'a [u8]);

impl Tokens<'_> {
    fn skip(&mut self, len: usize) -> Option<()> {
        self.0 = self.0.get(len..)?;
        Some(())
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

    fn feature_reference(&mut self) -> Option<()> {
        let token = CanonicalFeatureReferenceToken::read(self.0)?;
        self.skip(token.raw().len())
    }

    fn object(&mut self) -> Option<()> {
        if self.literal(&[0xff]).is_some() {
            return Some(());
        }
        if let Some(token) = PayloadIndexToken::read(self.0) {
            return self.skip(token.raw().len());
        }
        self.feature_reference()
    }
}

/// Reads `00 00, object, feature_number, tagged, (01 | tagged), small[2],
/// compact[3], (01 | 03), (01 | 02), state, small[2], bool[2], small, 00,
/// group_count, ordinal[2]` at the start of `bytes`.
fn state_frame(bytes: &[u8]) -> Option<OperationState> {
    let mut tokens = Tokens(bytes);
    tokens.literal(&[0x00, 0x00])?;
    tokens.object()?;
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
    let [first, second, third, fourth, fifth, zero, groups] = tokens.array::<7>()?;
    tokens.feature_reference()?;
    tokens.feature_reference()?;
    (matches!(kind, 0x01 | 0x03)
        && matches!(form, 0x01 | 0x02)
        && small
            .into_iter()
            .chain([first, second, fifth, groups])
            .all(|value| value <= SMALL_MAX)
        && third <= 1
        && fourth <= 1
        && zero == 0)
        .then_some(OperationState(state))
}

#[cfg(test)]
mod tests;
