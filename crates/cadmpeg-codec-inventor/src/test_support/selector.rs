// SPDX-License-Identifier: Apache-2.0
//! Synthetic selector records that state their operands as generator attributes.

/// The feature source that a synthetic selector names.
pub(crate) const SELECTOR_SOURCE: u32 = 9;
/// The key that closes a synthetic selector.
pub(crate) const SELECTOR_KEY: u32 = 7;

/// Fields of a synthetic direct selector.
#[derive(Clone)]
pub(crate) struct DirectSelector {
    pub(crate) state: u32,
    pub(crate) form: u8,
    pub(crate) topology: u32,
    pub(crate) qualifier: u32,
    pub(crate) naming: u32,
    pub(crate) generators: Vec<u32>,
    pub(crate) secondary: Vec<u32>,
    pub(crate) suffix: u8,
}

impl DirectSelector {
    pub(crate) fn new() -> Self {
        Self {
            state: u32::MAX,
            form: 5,
            topology: 2,
            qualifier: 0,
            naming: 2,
            generators: vec![31, 37],
            secondary: vec![3],
            suffix: 0,
        }
    }

    /// The record through its suffix byte, which the direct and the entity
    /// selector share.
    pub(crate) fn head(&self, version: u8) -> Vec<u8> {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(&0_u32.to_le_bytes());
        bytes.extend_from_slice(&1_u16.to_le_bytes());
        for word in [0_u32, 0] {
            bytes.extend_from_slice(&word.to_le_bytes());
        }
        if version >= 28 {
            bytes.extend_from_slice(&0_u32.to_le_bytes());
        }
        for word in [0x8000_0003_u32, SELECTOR_SOURCE, self.state] {
            bytes.extend_from_slice(&word.to_le_bytes());
        }
        bytes.extend_from_slice(&[1, self.form]);
        for word in [0x8000_000a_u32, self.topology] {
            bytes.extend_from_slice(&word.to_le_bytes());
        }
        if !matches!(version, 16 | 17 | 19..=21) {
            bytes.extend_from_slice(&self.qualifier.to_le_bytes());
        }
        bytes.extend_from_slice(&self.naming.to_le_bytes());
        for values in [&self.generators, &self.secondary] {
            bytes.extend_from_slice(&8_u16.to_le_bytes());
            bytes.extend_from_slice(&0x3000_u16.to_le_bytes());
            bytes.extend_from_slice(
                &u32::try_from(values.len())
                    .expect("small list")
                    .to_le_bytes(),
            );
            if !values.is_empty() {
                bytes.extend_from_slice(&[8, 0, 0, 0]);
            }
            for value in values {
                bytes.extend_from_slice(&value.to_le_bytes());
            }
        }
        bytes.push(self.suffix);
        bytes
    }

    pub(crate) fn bytes(&self, version: u8) -> Vec<u8> {
        let mut bytes = self.head(version);
        for word in [0x8000_0008_u32, 0x8000_0004, SELECTOR_KEY] {
            bytes.extend_from_slice(&word.to_le_bytes());
        }
        bytes
    }
}
