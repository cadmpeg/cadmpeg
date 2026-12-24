// SPDX-License-Identifier: Apache-2.0
//! The offsets of Design entity headers by stream.

use std::collections::HashMap;

use crate::ids::native_stream;
use crate::records::entity_header::DesignEntityHeader;

/// The byte offsets of entity headers, in ascending order for each stream.
pub(super) struct EntityOffsets<'a>(HashMap<&'a str, Vec<u64>>);

impl<'a> EntityOffsets<'a> {
    pub(super) fn of(entities: impl IntoIterator<Item = &'a DesignEntityHeader>) -> Self {
        Self::from_pairs(
            entities
                .into_iter()
                .filter_map(|entity| Some((native_stream(&entity.id)?, entity.byte_offset))),
        )
    }

    fn from_pairs(pairs: impl IntoIterator<Item = (&'a str, u64)>) -> Self {
        let mut streams = HashMap::<_, Vec<_>>::new();
        for (stream, offset) in pairs {
            streams.entry(stream).or_default().push(offset);
        }
        for offsets in streams.values_mut() {
            offsets.sort_unstable();
        }
        Self(streams)
    }

    /// The least offset in `stream` that is greater than `offset`.
    pub(super) fn next_after(&self, stream: &str, offset: u64) -> Option<u64> {
        let offsets = self.0.get(stream)?;
        let next = offsets.partition_point(|&candidate| candidate <= offset);
        offsets.get(next).copied()
    }
}

#[cfg(test)]
mod tests {
    use super::EntityOffsets;

    #[test]
    fn next_offset_skips_duplicates_of_the_same_offset() {
        let offsets = EntityOffsets::from_pairs([("a", 30), ("a", 10), ("a", 10), ("a", 30)]);
        assert_eq!(offsets.next_after("a", 10), Some(30));
        assert_eq!(offsets.next_after("a", 30), None);
    }

    #[test]
    fn next_offset_follows_offsets_that_no_entity_holds() {
        let offsets = EntityOffsets::from_pairs([("a", 40), ("a", 10), ("a", 20)]);
        assert_eq!(offsets.next_after("a", 0), Some(10));
        assert_eq!(offsets.next_after("a", 15), Some(20));
        assert_eq!(offsets.next_after("a", 21), Some(40));
    }

    #[test]
    fn last_offset_has_no_next_offset() {
        let offsets = EntityOffsets::from_pairs([("a", 10), ("a", u64::MAX)]);
        assert_eq!(offsets.next_after("a", 10), Some(u64::MAX));
        assert_eq!(offsets.next_after("a", u64::MAX), None);
    }

    #[test]
    fn next_offset_stays_in_its_stream() {
        let offsets = EntityOffsets::from_pairs([("a", 10), ("b", 20), ("a", 30)]);
        assert_eq!(offsets.next_after("a", 10), Some(30));
        assert_eq!(offsets.next_after("b", 10), Some(20));
        assert_eq!(offsets.next_after("b", 20), None);
        assert_eq!(offsets.next_after("c", 0), None);
    }

    #[test]
    fn no_entities_give_no_next_offset() {
        let offsets = EntityOffsets::from_pairs([]);
        assert_eq!(offsets.next_after("a", 0), None);
    }
}
