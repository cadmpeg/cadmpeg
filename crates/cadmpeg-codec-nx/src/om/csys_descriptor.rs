// SPDX-License-Identifier: Apache-2.0
//! Datum-CSYS descriptor identities and bounded source positions.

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
        let mut at = 0;
        super::unique_candidate(
            std::iter::from_fn(|| {
                while at < bytes.len() && !is_identity_byte(bytes[at]) {
                    at += 1;
                }
                if at >= bytes.len() {
                    return None;
                }
                let start = at;
                while at < bytes.len() && is_identity_byte(bytes[at]) {
                    at += 1;
                }
                Some((start, at))
            })
            .filter(|(start, end)| (30..=32).contains(&(end - start))),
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
        let parsed = Self::read(&bytes)
            .ok_or("prefix/identity/suffix must contain one maximal descriptor identity")?;
        if parsed.prefix != prefix || &parsed.identity != identity || parsed.suffix != suffix {
            return Err("prefix/identity/suffix disagree with the maximal identity run");
        }
        Ok(parsed)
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
}

impl LocatedCsysDescriptor {
    pub(crate) fn new(
        descriptor: CsysDescriptor,
        source_offset: u64,
    ) -> Result<Self, &'static str> {
        source_offset
            .checked_add(cadmpeg_core::decode::u64_from_index(
                descriptor.prefix.len(),
            ))
            .ok_or("source_offset overflows identity_source_offset")?;
        Ok(Self {
            descriptor,
            source_offset,
        })
    }
    pub(crate) fn descriptor(&self) -> &CsysDescriptor {
        &self.descriptor
    }
    pub(crate) fn source_offset(&self) -> u64 {
        self.source_offset
    }
    pub(crate) fn identity_source_offset(&self) -> u64 {
        self.source_offset + cadmpeg_core::decode::u64_from_index(self.descriptor.prefix.len())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "u8", into = "u8")]
#[repr(u8)]
pub(crate) enum CsysDescriptorSlot {
    Five = 5,
    Six = 6,
    Seven = 7,
}

impl TryFrom<u8> for CsysDescriptorSlot {
    type Error = &'static str;
    fn try_from(value: u8) -> Result<Self, Self::Error> {
        match value {
            5 => Ok(Self::Five),
            6 => Ok(Self::Six),
            7 => Ok(Self::Seven),
            _ => Err("reference_ordinal must be 5, 6, or 7"),
        }
    }
}
impl From<CsysDescriptorSlot> for u8 {
    fn from(value: CsysDescriptorSlot) -> Self {
        match value {
            CsysDescriptorSlot::Five => 5,
            CsysDescriptorSlot::Six => 6,
            CsysDescriptorSlot::Seven => 7,
        }
    }
}
