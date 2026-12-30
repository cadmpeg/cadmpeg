// SPDX-License-Identifier: Apache-2.0
//! Exact draft identity prefixes and bounded identity frames.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::compact::{CompactIndexAtom, NullableCompactIndex};
use super::discriminators::DraftIdentityBranch;
use cadmpeg_core::decode::u64_from_index;
use serde::Serialize;

/// Decoded prefix fields used only at the native wire boundary.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, cadmpeg_derive::DeserializeTagged)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(crate) enum DraftIdentityForm {
    IndexedBranch {
        first_index: u32,
        second_index: Option<u32>,
        branch: DraftIdentityBranch,
    },
    Tagged {
        index: Option<u32>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Prefix {
    IndexedBranch {
        first: CompactIndexAtom,
        second: Option<CompactIndexAtom>,
        branch: DraftIdentityBranch,
    },
    Tagged {
        index: Option<CompactIndexAtom>,
    },
}

impl Prefix {
    fn read(bytes: &[u8]) -> Option<Self> {
        if bytes.first() != Some(&0x41) {
            return None;
        }
        if bytes.get(1) == Some(&0xf0) {
            let index = NullableCompactIndex::read(bytes, 2)?;
            let end = 2_usize.checked_add(index.raw().len())?;
            (bytes.get(end..end.checked_add(3_usize)?) == Some(&[0xff, 0x02, 0x01]))
                .then_some(Self::Tagged { index: index.atom })
        } else {
            let first = CompactIndexAtom::read(bytes.get(1..)?)?;
            let at = 1_usize.checked_add(first.raw().len())?;
            if bytes.get(at) != Some(&0xf0) {
                return None;
            }
            let second_at = at.checked_add(1_usize)?;
            let second = NullableCompactIndex::read(bytes, second_at)?;
            let at = second_at.checked_add(second.raw().len())?;
            let branch = DraftIdentityBranch::try_from(*bytes.get(at)?).ok()?;
            (bytes.get(at.checked_add(1_usize)?) == Some(&0x01)).then_some(Self::IndexedBranch {
                first,
                second: second.atom,
                branch,
            })
        }
    }

    #[cfg(test)]
    fn raw(&self) -> Vec<u8> {
        let (bytes, len) = self.raw_stack();
        bytes[..len].to_vec()
    }

    fn raw_stack(&self) -> ([u8; 8], usize) {
        fn nullable(atom: Option<&CompactIndexAtom>) -> &[u8] {
            atom.map_or(&[0xff], CompactIndexAtom::raw)
        }
        let mut bytes = [0_u8; 8];
        let mut at = 0_usize;
        let mut append = |part: &[u8]| {
            if let Some((end, dst)) = at
                .checked_add(part.len())
                .and_then(|end| Some((end, bytes.get_mut(at..end)?)))
            {
                dst.copy_from_slice(part);
                at = end;
            }
        };
        match self {
            Self::IndexedBranch {
                first,
                second,
                branch,
            } => {
                append(&[0x41]);
                append(first.raw());
                append(&[0xf0]);
                append(nullable(second.as_ref()));
                append(&[u8::from(*branch), 0x01]);
            }
            Self::Tagged { index } => {
                append(&[0x41, 0xf0]);
                append(nullable(index.as_ref()));
                append(&[0xff, 0x02, 0x01]);
            }
        }
        (bytes, at)
    }

    fn byte_len(&self) -> usize {
        let nullable_len = |atom: &Option<CompactIndexAtom>| {
            atom.as_ref().map_or(1_usize, |atom| atom.raw().len())
        };
        match self {
            Self::IndexedBranch { first, second, .. } => {
                [4_usize, first.raw().len(), nullable_len(second)]
                    .into_iter()
                    .sum()
            }
            Self::Tagged { index } => [5_usize, nullable_len(index)].into_iter().sum(),
        }
    }

    fn form(&self) -> DraftIdentityForm {
        match self {
            Self::IndexedBranch {
                first,
                second,
                branch,
            } => DraftIdentityForm::IndexedBranch {
                first_index: first.value(),
                second_index: second.map(CompactIndexAtom::value),
                branch: *branch,
            },
            Self::Tagged { index } => DraftIdentityForm::Tagged {
                index: index.map(CompactIndexAtom::value),
            },
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DraftIdentityFrame {
    prefix: Prefix,
    identity: String,
    offset: u64,
    identity_offset: u64,
}

impl DraftIdentityFrame {
    pub(super) fn read(bytes: &[u8], offset: usize) -> Option<Self> {
        let prefix = bytes.get(offset..).and_then(Prefix::read)?;
        let start = offset.checked_add(prefix.byte_len())?;
        let tail = bytes.get(start..)?;
        let len = tail
            .iter()
            .take_while(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(byte))
            .count();
        if len == 0 || tail.get(len) != Some(&b'?') {
            return None;
        }
        let identity = std::str::from_utf8(&tail[..len]).ok()?.to_owned();
        Some(Self {
            prefix,
            identity,
            offset: u64_from_index(offset),
            identity_offset: u64_from_index(start),
        })
    }

    pub(crate) fn from_wire(
        prefix: &[u8],
        form: DraftIdentityForm,
        identity: String,
        offset: u64,
    ) -> Result<Self, &'static str> {
        let parsed = super::check_wire(
            Prefix::read(prefix),
            |parsed| parsed.byte_len() == prefix.len(),
            "prefix is not a complete draft identity prefix",
            "prefix is not a complete draft identity prefix",
        )?;
        if parsed.form() != form {
            return Err("form disagrees with prefix");
        }
        if identity.is_empty()
            || !identity
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        {
            return Err("identity must contain nonempty lowercase hexadecimal digits");
        }
        let identity_offset = super::checked_relocate(offset, parsed.byte_len())
            .ok_or("payload_offset overflows identity_payload_offset")?;
        Ok(Self {
            prefix: parsed,
            identity,
            offset,
            identity_offset,
        })
    }

    pub(crate) fn offset(&self) -> u64 {
        self.offset
    }
    #[cfg(test)]
    pub(crate) fn prefix(&self) -> Vec<u8> {
        self.prefix.raw()
    }
    pub(crate) fn prefix_stack(&self) -> ([u8; 8], usize) {
        self.prefix.raw_stack()
    }
    pub(crate) fn form(&self) -> DraftIdentityForm {
        self.prefix.form()
    }
    pub(crate) fn identity(&self) -> &str {
        &self.identity
    }
    pub(crate) fn identity_offset(&self) -> u64 {
        self.identity_offset
    }
}
