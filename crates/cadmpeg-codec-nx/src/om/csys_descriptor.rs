// SPDX-License-Identifier: Apache-2.0
//! Datum-CSYS descriptor identities and bounded source positions.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(try_from = "String")]
pub(crate) struct CsysIdentity(String);

impl Serialize for CsysIdentity {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.0)
    }
}

impl TryFrom<String> for CsysIdentity {
    type Error = &'static str;
    fn try_from(value: String) -> Result<Self, Self::Error> {
        if !(30..=32).contains(&value.len()) || !value.bytes().all(is_identity_byte) {
            return Err("identity must contain 30 through 32 lowercase hexadecimal digits");
        }
        Ok(Self(value))
    }
}

impl CsysIdentity {
    pub(crate) fn as_str(&self) -> &str {
        &self.0
    }
}

fn is_identity_byte(byte: u8) -> bool {
    byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CsysDescriptor {
    prefix: Vec<u8>,
    identity: CsysIdentity,
    suffix: Vec<u8>,
}

impl CsysDescriptor {
    fn identity_bounds(bytes: &[u8]) -> Option<(usize, usize)> {
        let mut at = 0_usize;
        super::unique_candidate(
            std::iter::from_fn(|| {
                let tail = bytes.get(at..)?;
                let rel_start = tail.iter().position(|&b| is_identity_byte(b))?;
                let start = at.checked_add(rel_start)?;
                let run_len = tail
                    .get(rel_start..)?
                    .iter()
                    .take_while(|&&b| is_identity_byte(b))
                    .count();
                let end = start.checked_add(run_len)?;
                at = end;
                Some((start, end))
            })
            .filter(|(start, end)| {
                end.checked_sub(*start)
                    .is_some_and(|len| (30..=32).contains(&len))
            }),
        )
    }

    pub(super) fn read(bytes: &[u8]) -> Option<Self> {
        let (start, end) = Self::identity_bounds(bytes)?;
        Some(Self {
            prefix: bytes[..start].to_vec(),
            identity: CsysIdentity(bytes[start..end].iter().copied().map(char::from).collect()),
            suffix: bytes[end..].to_vec(),
        })
    }

    pub(crate) fn from_wire(
        prefix: &[u8],
        identity: &CsysIdentity,
        suffix: &[u8],
    ) -> Result<Self, &'static str> {
        let mut bytes = prefix.to_vec();
        bytes.extend_from_slice(identity.as_str().as_bytes());
        bytes.extend_from_slice(suffix);
        super::check_wire(
            Self::read(&bytes),
            |parsed| {
                parsed.prefix == prefix && &parsed.identity == identity && parsed.suffix == suffix
            },
            "prefix/identity/suffix must contain one maximal descriptor identity",
            "prefix/identity/suffix disagree with the maximal identity run",
        )
    }

    pub(crate) fn prefix(&self) -> &[u8] {
        &self.prefix
    }
    pub(crate) fn identity(&self) -> &CsysIdentity {
        &self.identity
    }
    pub(crate) fn suffix(&self) -> &[u8] {
        &self.suffix
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LocatedCsysDescriptor {
    descriptor: CsysDescriptor,
    source_offset: u64,
    identity_source_offset: u64,
}

impl LocatedCsysDescriptor {
    pub(crate) fn new(
        descriptor: CsysDescriptor,
        source_offset: u64,
    ) -> Result<Self, &'static str> {
        let identity_source_offset = source_offset
            .checked_add(cadmpeg_core::decode::u64_from_index(
                descriptor.prefix.len(),
            ))
            .ok_or("source_offset overflows identity_source_offset")?;
        Ok(Self {
            descriptor,
            source_offset,
            identity_source_offset,
        })
    }
    pub(crate) fn descriptor(&self) -> &CsysDescriptor {
        &self.descriptor
    }
    pub(crate) fn source_offset(&self) -> u64 {
        self.source_offset
    }
    pub(crate) fn identity_source_offset(&self) -> u64 {
        self.identity_source_offset
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, cadmpeg_derive::WireCode)]
#[serde(try_from = "u8", into = "u8")]
#[repr(u8)]
#[wire(repr = u8, error = "reference_ordinal must be 5, 6, or 7")]
pub(crate) enum CsysDescriptorSlot {
    Five = 5,
    Six = 6,
    Seven = 7,
}
