// SPDX-License-Identifier: Apache-2.0
//! Synthetic reference lists, as record bytes and as decoded values.

use crate::pmdc::{PmDcListMetadata, PmDcReference, PmDcReferenceList};
use crate::test_support::test_fixtures::{push_u16, push_u32};

/// Appends a list of kind `marker`: the `0x3000` word, the count, and for a
/// non-empty list the `metadata` words and the references as given.
pub(crate) fn push_list(bytes: &mut Vec<u8>, marker: u16, metadata: &[u32], references: &[u32]) {
    push_u16(bytes, marker);
    push_u16(bytes, 0x3000);
    push_u32(
        bytes,
        u32::try_from(references.len()).expect("fixture reference count"),
    );
    if !references.is_empty() {
        for &word in metadata.iter().chain(references) {
            push_u32(bytes, word);
        }
    }
}

/// Appends a type-2 list whose metadata is the count and a zero word.
pub(crate) fn push_reference_list(bytes: &mut Vec<u8>, references: &[u32]) {
    let count = u32::try_from(references.len()).expect("fixture reference count");
    push_list(bytes, 2, &[count, 0], references);
}

/// The bytes of [`push_reference_list`].
pub(crate) fn reference_list_bytes(references: &[u32]) -> Vec<u8> {
    let mut bytes = Vec::new();
    push_reference_list(&mut bytes, references);
    bytes
}

/// A decoded list of kind `marker` whose metadata, present for a non-empty
/// list, is `first` and a zero word.
pub(crate) fn typed_list(
    marker: u16,
    first: u32,
    references: Vec<PmDcReference>,
) -> PmDcReferenceList {
    PmDcReferenceList::new(
        marker,
        (!references.is_empty()).then_some(PmDcListMetadata::U32([first, 0])),
        references,
    )
    .expect("fixture list metadata matches length")
}

/// A [`typed_list`] whose first metadata word is the count.
pub(crate) fn counted_list(marker: u16, references: Vec<PmDcReference>) -> PmDcReferenceList {
    let count = u32::try_from(references.len()).expect("fixture reference count");
    typed_list(marker, count, references)
}

/// A type-2 [`typed_list`] of packed reference words.
pub(crate) fn packed_list(first: u32, values: &[u32]) -> PmDcReferenceList {
    typed_list(
        2,
        first,
        values
            .iter()
            .copied()
            .map(PmDcReference::from_packed)
            .collect(),
    )
}
