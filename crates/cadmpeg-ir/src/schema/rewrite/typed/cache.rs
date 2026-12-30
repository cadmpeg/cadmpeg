// SPDX-License-Identifier: Apache-2.0
//! Borrowed replacement lookup over keys in byte order.

use std::collections::HashMap;

use cadmpeg_core::CodecError;

use crate::identity_hash::FastBuildHasher;

/// Borrowed replacements require unique keys in byte order.
#[derive(Debug, Default)]
pub struct TextReplacements<'ctx> {
    values: HashMap<&'ctx str, &'ctx str, FastBuildHasher>,
}

impl<'ctx> TextReplacements<'ctx> {
    /// Build a lookup from unique keys in byte order.
    pub fn build<K: AsRef<str> + 'ctx>(
        replacements: impl ExactSizeIterator<Item = (&'ctx K, &'ctx String)>,
    ) -> Result<Self, CodecError> {
        let mut values =
            HashMap::with_capacity_and_hasher(replacements.len(), FastBuildHasher::default());
        let mut previous: Option<&'ctx str> = None;
        for (source, target) in replacements {
            let source = source.as_ref();
            if let Some(prev) = previous {
                if prev >= source {
                    return Err(CodecError::malformed(
                        "text replacements must have unique keys in byte order",
                    ));
                }
            }
            previous = Some(source);
            values.insert(source, target.as_str());
        }
        Ok(Self { values })
    }

    pub(super) fn get(&self, source: &str) -> Option<&'ctx str> {
        self.values.get(source).copied()
    }
}

#[cfg(test)]
mod tests;
