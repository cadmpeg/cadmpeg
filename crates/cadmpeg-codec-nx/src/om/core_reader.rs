// SPDX-License-Identifier: Apache-2.0
//! Bounded reference and result-frame reads shared by complete operation cores.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::body_write::BodyWriteIndex;
use super::compact::CompactIndexAtom;
use super::reference_index::{FeatureReferenceToken, PayloadIndexToken};
use super::scalar::ShiftedBinary64;
use super::state_index::StateIndexToken;
use super::PayloadObjectReference;
use std::num::NonZeroU8;

/// Passes `expected` at `at`. The cursor does not move when other bytes stand there.
pub(super) fn literal(bytes: &[u8], at: &mut usize, expected: &[u8]) -> Option<()> {
    bytes.get(*at..)?.starts_with(expected).then_some(())?;
    *at = at.checked_add(expected.len())?;
    Some(())
}

/// Reads the feature reference at `at` and moves `at` past it.
pub(super) fn feature_token(bytes: &[u8], at: &mut usize) -> Option<FeatureReferenceToken> {
    let token = FeatureReferenceToken::read(bytes.get(*at..)?)?;
    *at = at.checked_add(token.raw().len())?;
    Some(token)
}

/// Reads the payload reference at `at` and moves `at` past it.
pub(super) fn payload_token(bytes: &[u8], at: &mut usize) -> Option<PayloadIndexToken> {
    let token = PayloadIndexToken::read(bytes.get(*at..)?)?;
    *at = at.checked_add(token.raw().len())?;
    Some(token)
}

pub(super) struct Reader<'a> {
    pub(super) bytes: &'a [u8],
    pub(super) at: usize,
}
impl<'a> Reader<'a> {
    pub(super) fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        cadmpeg_core::bytes::take_at(self.bytes, &mut self.at, n)
    }
    pub(super) fn byte(&mut self) -> Option<u8> {
        self.take(1)?.first().copied()
    }
    pub(super) fn fixed(&mut self, expected: &[u8]) -> Option<()> {
        literal(self.bytes, &mut self.at, expected)
    }
    pub(super) fn zero_or_binary64(&mut self) -> Option<()> {
        if self.bytes.get(self.at) == Some(&0) {
            self.byte()?;
        } else {
            ShiftedBinary64::read(self.take(8)?)?;
        }
        Some(())
    }
    /// Reads `01` and a count byte of at least two: the declared count, and
    /// the number of entries, which is one less.
    pub(super) fn counted(&mut self) -> Option<(u8, u8)> {
        self.fixed(b"\x01")?;
        let count = self.byte()?;
        Some((count, count.checked_sub(1).filter(|n| *n > 0)?))
    }
    pub(super) fn feature(&mut self) -> Option<FeatureReferenceToken> {
        feature_token(self.bytes, &mut self.at)
    }
    pub(super) fn payload(&mut self) -> Option<PayloadIndexToken> {
        payload_token(self.bytes, &mut self.at)
    }
    /// [`Self::payload`] with its place, for a reader whose bytes start at `origin`.
    pub(super) fn payload_reference(
        &mut self,
        origin: usize,
    ) -> Option<PayloadObjectReference<PayloadIndexToken>> {
        let offset = origin.checked_add(self.at)?;
        let token = self.payload()?;
        Some(PayloadObjectReference { offset, token })
    }
    pub(super) fn body(&mut self) -> Option<BodyWriteIndex> {
        let token = BodyWriteIndex::read(self.bytes.get(self.at..)?)?;
        self.at = self.at.checked_add(token.raw().len())?;
        Some(token)
    }
    pub(super) fn compact(&mut self) -> Option<CompactIndexAtom> {
        let atom = CompactIndexAtom::read(self.bytes.get(self.at..)?)?;
        self.at = self.at.checked_add(usize::from(atom.byte_len()))?;
        Some(atom)
    }
    pub(super) fn state_index(&mut self) -> Option<StateIndexToken> {
        let token = StateIndexToken::read_at(self.bytes, self.at)?;
        self.at = self.at.checked_add(token.raw().len())?;
        Some(token)
    }
    /// Reads the `UGS::ModlDirect::Constrain::ManagerOptions` core header:
    /// tolerance (`zero_or_binary64`), `03 50 44 00 00`, one compact token,
    /// `46`, two state-index tokens separated by `01`, `01 01`, one varying
    /// byte, and `04 02 01 02 01 00 00 00 00`. Varying field meanings stay
    /// unnamed.
    pub(super) fn manager_options(&mut self) -> Option<()> {
        self.zero_or_binary64()?;
        self.fixed(b"\x03\x50\x44\0\0")?;
        self.compact()?;
        self.fixed(b"\x46")?;
        self.state_index()?;
        self.fixed(b"\x01")?;
        self.state_index()?;
        self.fixed(b"\x01\x01")?;
        self.byte()?;
        self.fixed(b"\x04\x02\x01\x02\x01\0\0\0\0")
    }
    pub(super) fn body_write_frame(&mut self) -> Option<u8> {
        self.fixed(b"\x01\x02")?;
        self.byte()?;
        self.body()?;
        self.fixed(b"\x97\x75\x01\x02")?;
        let endpoint = NonZeroU8::new(self.byte()?)?.get();
        self.body()?;
        Some(endpoint)
    }
    pub(super) fn image(&mut self) -> Option<(NonZeroU8, BodyWriteIndex, usize)> {
        let class = NonZeroU8::new(self.byte()?)?;
        let offset = self.at;
        let image = self.body()?;
        self.fixed(b"\xff\0\0\0\x0b\0\xf0\x01\x02\x02")?;
        self.feature()?;
        self.fixed(b"\x01")?;
        Some((class, image, offset))
    }
    pub(super) fn inherited_prefix(&mut self, control: [u8; 2]) -> Option<()> {
        self.fixed(b"\x0d\x01\x02\x01\0\0\0")?;
        self.feature()?;
        self.fixed(b"\x01\x01\x01\x01\x02")?;
        let triplet = self.take(3)?;
        self.fixed(triplet)?;
        self.fixed(b"\x01\0\0\xff\0\xff")?;
        self.byte()?;
        self.fixed(b"\xc0\x1f\xff\xff\x01")?;
        self.fixed(&control)
    }
    pub(super) fn inherited_tail(&mut self, control: [u8; 2]) -> Option<()> {
        self.inherited_prefix(control)?;
        self.feature()?;
        self.feature()?;
        self.fixed(b"\x01\x03\x02")
    }
    pub(super) fn repeated_ordinal(&mut self) -> Option<()> {
        let ordinal = self.feature()?;
        (self.feature()?.raw() == ordinal.raw()).then_some(())
    }
    pub(super) fn record_end(&mut self) -> Option<()> {
        self.repeated_ordinal()?;
        self.feature()?;
        self.fixed(b"\0")?;
        (self.at == self.bytes.len()).then_some(())
    }
}
