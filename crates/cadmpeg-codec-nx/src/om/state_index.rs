// SPDX-License-Identifier: Apache-2.0
//! Nullable and required operation-state index tokens.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum IndexBytes {
    Direct(u8),
    Compact([u8; 2]),
    Word([u8; 3]),
    Packed([u8; 3]),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct StateIndexToken(IndexBytes);

impl StateIndexToken {
    pub(crate) fn read_at(bytes: &[u8], at: usize) -> Option<Self> {
        let bytes = match bytes.get(at..)? {
            [value @ 0x00..=0x7f, ..] => IndexBytes::Direct(*value),
            [marker @ 0x80..=0x8f, value, ..] => IndexBytes::Compact([*marker, *value]),
            [marker @ (0x90 | 0xf1), a, b, ..] => IndexBytes::Word([*marker, *a, *b]),
            [marker @ 0xa0..=0xaf, a, b, ..] => IndexBytes::Packed([*marker, *a, *b]),
            _ => return None,
        };
        Some(Self(bytes))
    }

    pub(crate) fn from_wire(value: u32, raw: &[u8]) -> Result<Self, &'static str> {
        let token = Self::read_at(raw, 0)
            .filter(|token| token.raw().len() == raw.len())
            .ok_or("invalid non-null state-index token")?;
        if token.value() != value {
            return Err("decoded value disagrees with raw token");
        }
        Ok(token)
    }

    pub(crate) fn value(self) -> u32 {
        match self.0 {
            IndexBytes::Direct(value) => u32::from(value),
            IndexBytes::Compact([marker, value]) => {
                (u32::from(marker - 0x80) << 8) | u32::from(value)
            }
            IndexBytes::Word([_, a, b]) => (u32::from(a) << 8) | u32::from(b),
            IndexBytes::Packed([marker, a, b]) => {
                (u32::from(marker - 0xa0) << 16) | (u32::from(a) << 8) | u32::from(b)
            }
        }
    }

    pub(super) fn byte_len(self) -> u8 {
        match self.0 {
            IndexBytes::Direct(_) => 1,
            IndexBytes::Compact(_) => 2,
            IndexBytes::Word(_) | IndexBytes::Packed(_) => 3,
        }
    }

    pub(crate) fn raw(&self) -> &[u8] {
        match &self.0 {
            IndexBytes::Direct(value) => std::slice::from_ref(value),
            IndexBytes::Compact(bytes) => bytes,
            IndexBytes::Word(bytes) | IndexBytes::Packed(bytes) => bytes,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct OperationStateIndex {
    token: Option<StateIndexToken>,
}

impl OperationStateIndex {
    pub(super) fn read_at(bytes: &[u8], at: usize, base_offset: usize) -> Option<Self> {
        let token = if *bytes.get(at)? == 0xff {
            None
        } else {
            Some(StateIndexToken::read_at(bytes, at)?)
        };
        base_offset.checked_add(at)?;
        Some(Self { token })
    }

    pub(super) fn token(self) -> Option<StateIndexToken> {
        self.token
    }

    pub(super) fn raw(&self) -> &[u8] {
        self.token.as_ref().map_or(&[0xff], StateIndexToken::raw)
    }
}
