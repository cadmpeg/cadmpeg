// SPDX-License-Identifier: Apache-2.0
//! Exact forty-byte datum-plane descriptors.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::compact::CompactIndexAtom;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PlaneDescriptor {
    identity: String,
    schema: CompactIndexAtom,
    label: String,
}

impl PlaneDescriptor {
    fn parse(bytes: &[u8]) -> Option<(&[u8], CompactIndexAtom, &[u8])> {
        if bytes.len() != 40 {
            return None;
        }
        let delimiter = bytes.iter().position(|byte| *byte == b'?')?;
        let identity = bytes.get(..delimiter)?;
        if identity.is_empty()
            || !identity
                .iter()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(byte))
        {
            return None;
        }
        let suffix = bytes.get(delimiter..)?;
        if suffix.get(..2) != Some(b"?A") {
            return None;
        }
        let schema = CompactIndexAtom::read(suffix.get(2..)?)?;
        let schema_end = 2_usize.checked_add(schema.raw().len())?;
        let label_start = schema_end.checked_add(3_usize)?;
        if suffix.get(schema_end..label_start) != Some(&[0xff, 0x02, 0x01]) {
            return None;
        }
        let label = suffix.get(label_start..)?;
        if label.is_empty() || !label.iter().all(u8::is_ascii_graphic) {
            return None;
        }
        Some((identity, schema, label))
    }

    pub(crate) fn read(bytes: &[u8]) -> Option<Self> {
        let (identity, schema, label) = Self::parse(bytes)?;
        Some(Self {
            identity: identity.iter().copied().map(char::from).collect(),
            schema,
            label: label.iter().copied().map(char::from).collect(),
        })
    }

    pub(crate) fn from_wire(
        identity: &str,
        suffix: &[u8],
        schema_index: u32,
        label: &str,
    ) -> Result<Self, &'static str> {
        let mut bytes = identity.as_bytes().to_vec();
        bytes.extend_from_slice(suffix);
        let descriptor = super::check_wire(
            Self::read(&bytes),
            |descriptor| descriptor.identity() == identity,
            "identity/suffix must form a forty-byte datum-plane descriptor",
            "identity disagrees with descriptor delimiter",
        )?;
        if descriptor.schema_index() != schema_index {
            return Err("schema_index disagrees with suffix");
        }
        if descriptor.label() != label {
            return Err("label disagrees with suffix");
        }
        Ok(descriptor)
    }

    pub(crate) fn identity(&self) -> &str {
        &self.identity
    }
    pub(crate) fn schema_index(&self) -> u32 {
        self.schema.value()
    }
    pub(crate) fn label(&self) -> &str {
        &self.label
    }
    #[cfg(test)]
    pub(crate) fn suffix(&self) -> Vec<u8> {
        self.suffix_bytes().collect()
    }
    pub(crate) fn suffix_bytes(&self) -> impl Iterator<Item = u8> + Clone + '_ {
        b"?A"
            .iter()
            .chain(self.schema.raw())
            .chain(&[0xff, 0x02, 0x01])
            .chain(self.label.as_bytes())
            .copied()
    }
}
