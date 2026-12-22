// SPDX-License-Identifier: Apache-2.0
//! Joined payload bytes and the source spans that produced them.

use cadmpeg_core::decode::u64_from_index;
use std::collections::BTreeMap;

struct SourceSpan {
    byte_len: u64,
    source_offset: u64,
}

pub(super) struct JoinedPayload {
    bytes: Vec<u8>,
    sources: Vec<SourceSpan>,
}

impl JoinedPayload {
    pub(super) fn from_source<'a>(
        ids: impl IntoIterator<Item = &'a String>,
        blocks: &BTreeMap<String, (&[u8], u64)>,
    ) -> Option<Self> {
        let mut bytes = Vec::new();
        let mut sources = Vec::new();
        for id in ids {
            let (fragment, source_offset) = blocks.get(id).copied()?;
            source_offset.checked_add(u64_from_index(fragment.len()))?;
            bytes.extend_from_slice(fragment);
            sources.push(SourceSpan {
                byte_len: u64_from_index(fragment.len()),
                source_offset,
            });
        }
        Some(Self { bytes, sources })
    }

    pub(super) fn bytes(&self) -> &[u8] {
        &self.bytes
    }

    fn source_spans(&self) -> impl Iterator<Item = (u64, u64, u64)> + '_ {
        let mut at = 0;
        self.sources.iter().map(move |span| {
            let start = at;
            at += span.byte_len;
            (start, span.byte_len, span.source_offset)
        })
    }

    pub(super) fn source_offset_at(&self, index: usize) -> Option<u64> {
        self.source_offset(u64_from_index(index))
    }

    /// Source offsets of a pair's discriminator and of its two values.
    pub(super) fn pair_source_offsets(
        &self,
        offset: usize,
        value_offsets: [usize; 2],
    ) -> Option<(u64, [u64; 2])> {
        let [first, second] = value_offsets;
        Some((
            self.source_offset_at(offset)?,
            [
                self.source_offset_at(first)?,
                self.source_offset_at(second)?,
            ],
        ))
    }

    pub(super) fn source_offset(&self, relative: u64) -> Option<u64> {
        self.source_spans().find_map(|(start, length, source)| {
            (relative >= start && relative - start < length).then(|| source + (relative - start))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::JoinedPayload;
    use std::collections::BTreeMap;

    #[test]
    fn source_locations_follow_fragment_boundaries_and_skip_empty_blocks() {
        let ids = ["a".to_owned(), "empty".to_owned(), "b".to_owned()];
        let blocks = BTreeMap::from([
            ("a".to_owned(), (&[1, 2][..], 10)),
            ("empty".to_owned(), (&[][..], u64::MAX)),
            ("b".to_owned(), (&[3, 4, 5][..], 100)),
        ]);
        let joined = JoinedPayload::from_source(ids.iter(), &blocks).unwrap();
        assert_eq!(joined.bytes(), [1, 2, 3, 4, 5]);
        assert_eq!(
            [0, 1, 2, 4, 5, u64::MAX].map(|offset| joined.source_offset(offset)),
            [Some(10), Some(11), Some(100), Some(102), None, None]
        );
    }

    #[test]
    fn source_extent_overflow_is_rejected_at_construction() {
        let ids = ["a".to_owned()];
        let blocks = BTreeMap::from([("a".to_owned(), (&[1, 2][..], u64::MAX))]);
        assert!(JoinedPayload::from_source(ids.iter(), &blocks).is_none());
    }

    #[test]
    fn nx_sketch_payload_join_preserves_order_and_cross_block_values() {
        let ids = ["block#2".to_string(), "block#3".to_string()];
        let blocks = std::collections::BTreeMap::from([
            ("block#2".to_string(), (&[0x30, 0x43][..], 120_u64)),
            (
                "block#3".to_string(),
                (&[0x0c, 0xcc, 0xcc, 0xcc, 0xcd, 0x72][..], 900_u64),
            ),
        ]);
        let joined = crate::native::features::joined_payload::JoinedPayload::from_source(
            ids.iter(),
            &blocks,
        )
        .expect("required invariant");
        assert_eq!(
            joined.bytes(),
            [0x30, 0x43, 0x0c, 0xcc, 0xcc, 0xcc, 0xcd, 0x72]
        );
        assert_eq!(
            joined
                .source_spans()
                .map(|(start, _, _)| start)
                .collect::<Vec<_>>(),
            [0, 2]
        );
        assert_eq!(
            joined
                .source_spans()
                .map(|(_, length, _)| length)
                .collect::<Vec<_>>(),
            [2, 6]
        );
        assert_eq!(
            joined
                .source_spans()
                .map(|(_, _, source)| source)
                .collect::<Vec<_>>(),
            [120, 900]
        );

        let missing = ["block#2".to_string(), "missing".to_string()];
        assert!(
            crate::native::features::joined_payload::JoinedPayload::from_source(
                missing.iter(),
                &blocks
            )
            .is_none()
        );
    }
}
