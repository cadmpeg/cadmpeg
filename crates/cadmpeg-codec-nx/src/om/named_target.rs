// SPDX-License-Identifier: Apache-2.0
//! Complete named-target envelopes in reconstructed construction payloads.

use serde::{Deserialize, Serialize};

use super::reference_index::FeatureReferenceToken;
use cadmpeg_core::printable::PrintableString;

const PREFIX: &[u8] = &crate::layout::named_construction_target_prefix::MAGIC_VALUE;
const NAME_PREFIX: &[u8] = &crate::layout::named_construction_name_prefix::MAGIC_VALUE;

/// Feature-reference token with the shortest encoding required by this envelope.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(try_from = "FeatureReferenceToken")]
pub(crate) struct NamedTargetReference(FeatureReferenceToken);

impl TryFrom<FeatureReferenceToken> for NamedTargetReference {
    type Error = &'static str;

    fn try_from(token: FeatureReferenceToken) -> Result<Self, Self::Error> {
        let width = match token.value() {
            0..=127 => 1,
            128..=4095 => 2,
            _ => 3,
        };
        if token.byte_len() != width {
            return Err("raw_object_index: named target requires a canonical feature reference");
        }
        Ok(Self(token))
    }
}

impl Serialize for NamedTargetReference {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.0.serialize(serializer)
    }
}

impl NamedTargetReference {
    pub(crate) fn value(self) -> u32 {
        self.0.value()
    }

    pub(crate) fn byte_len(self) -> u8 {
        self.0.byte_len()
    }
}

pub(crate) struct NamedTarget<'a> {
    pub(crate) reference: NamedTargetReference,
    pub(crate) value: PrintableString<&'a str>,
    pub(crate) offset: usize,
}

impl<'a> NamedTarget<'a> {
    fn read(bytes: &'a [u8], offset: usize) -> Option<Self> {
        let field = bytes.get(offset..)?;
        if !field.starts_with(PREFIX) {
            return None;
        }
        let token = FeatureReferenceToken::read(field.get(PREFIX.len()..)?)?;
        let reference = NamedTargetReference::try_from(token).ok()?;
        let name_at = PREFIX.len() + usize::from(reference.byte_len());
        if !field.get(name_at..)?.starts_with(NAME_PREFIX) {
            return None;
        }
        let length_at = name_at + NAME_PREFIX.len();
        let length = usize::from(*field.get(length_at)?).checked_sub(2)?;
        let start = length_at + 1;
        let end = start.checked_add(length)?;
        if field.get(end) != Some(&0) {
            return None;
        }
        let value = PrintableString::new(std::str::from_utf8(field.get(start..end)?).ok()?).ok()?;
        Some(Self {
            reference,
            value,
            offset,
        })
    }

    pub(crate) fn reference_offset(&self) -> usize {
        self.offset + PREFIX.len()
    }

    pub(crate) fn name_offset(&self) -> usize {
        self.reference_offset() + usize::from(self.reference.byte_len()) + 2
    }
}

pub(crate) fn named_targets(bytes: &[u8]) -> Vec<NamedTarget<'_>> {
    let mut targets = Vec::new();
    for (offset, window) in bytes.windows(PREFIX.len()).enumerate() {
        if window == PREFIX {
            if let Some(target) = NamedTarget::read(bytes, offset) {
                targets.push(target);
            }
        }
    }
    targets
}
