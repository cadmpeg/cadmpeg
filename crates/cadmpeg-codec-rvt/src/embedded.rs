// SPDX-License-Identifier: Apache-2.0
//! Embedded family document discovery and lookup by 16-byte content key.
//!
//! Each loaded family in a Revit project stores its own element document as
//! keyed blocks inside `Partitions/<digits>` streams. Cross-checking each key
//! against `Global/ContentDocuments` distinguishes live loaded families from
//! deleted unreferenced family blocks.

use std::collections::{BTreeMap, BTreeSet};

use memchr::memmem;

/// Metadata collected for one embedded family content key.
#[derive(Debug, Clone, Default)]
pub(crate) struct EmbeddedFamilyInfo {
    /// Whether this 16-byte key occurs in `Global/ContentDocuments`.
    pub(crate) in_content_documents: bool,
    /// Host `Family` element ids whose record body references this key.
    pub(crate) family_element_ids: Vec<u64>,
    /// Partition indices holding groups for this key.
    pub(crate) partitions: BTreeSet<u32>,
    /// Channels present for this key.
    pub(crate) channels: BTreeSet<u64>,
    /// Count of channel-102 element records in this family document.
    pub(crate) ch102_record_count: usize,
    /// Class histogram for channel-102 records inside this family document.
    pub(crate) class_counts: BTreeMap<String, usize>,
}

/// Checks whether a 16-byte content key appears in the inflated
/// `Global/ContentDocuments` stream.
pub(crate) fn key_in_content_documents(content_docs: &[u8], key: &[u8; 16]) -> bool {
    if content_docs.len() < 16 {
        return false;
    }
    memmem::find(content_docs, key).is_some()
}

/// Short 16-hex-char prefix used inside CADIR identity keys.
#[inline]
pub(crate) fn content_key_short_hex(key: &[u8; 16]) -> String {
    cadmpeg_core::text::lower_hex(&key[..8])
}
