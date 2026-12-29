// SPDX-License-Identifier: Apache-2.0
//! Source E5 edge operands and the tails of their records.

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use serde::{Deserialize, Serialize};

use crate::families::e5::graph::{self, E5EdgeTail};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct CatiaE5EdgeRecord {
    pub(crate) id: String,
    byte_offset: u64,
    byte_len: u64,
    record_id: u32,
    object_references: [u32; 5],
    tail: E5EdgeTail,
}

pub(super) fn derive(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
) -> Result<Vec<CatiaE5EdgeRecord>, CodecError> {
    super::derive_e5_records(
        ctx,
        bytes,
        "edge-use",
        "admit CATIA E5 edge records",
        |header, payload| {
            if header.class_word.to_le_bytes()[0] != 0xff {
                return None;
            }
            let edge = graph::parse_edge_record(payload)?;
            Some(CatiaE5EdgeRecord {
                id: header.id,
                byte_offset: header.byte_offset,
                byte_len: header.byte_len,
                record_id: header.record_id,
                object_references: edge.references,
                tail: edge.tail,
            })
        },
    )
}

#[cfg(test)]
mod tests {
    use super::derive;
    use crate::test_support::test_e5::append_e5_record;
    use cadmpeg_core::serde_erase::json;

    fn frame(tail: &[u8], id: u32) -> Vec<u8> {
        let mut payload = vec![0x85, 0x8d, 0x8a, 0x90, 0x8e, 0x8f];
        payload.extend_from_slice(tail);
        let mut bytes = Vec::new();
        append_e5_record(&mut bytes, 0xff, id, &payload);
        bytes
    }

    #[test]
    fn unused_physical_edges_keep_repeated_persistent_ids_and_tails() {
        let stride = frame(&[0x01], 7).len();
        let mut bytes = Vec::new();
        for terminal in [0x01, 0x02, 0x21, 0x22, 0x25, 0x29, 0x2a] {
            bytes.extend(frame(&[terminal], 7));
        }
        let records = crate::test_support::with_service_context(|ctx| derive(ctx, &bytes))
            .expect("bounded source records");
        assert_eq!(records.len(), 7);
        for (index, record) in records.iter().enumerate() {
            assert_eq!(record.id, format!("catia:e5:edge-use#{}", index * stride));
            assert_eq!(
                record.byte_offset,
                cadmpeg_core::decode::u64_from_index(index * stride)
            );
            assert_eq!(
                record.byte_len,
                cadmpeg_core::decode::u64_from_index(stride)
            );
            assert_eq!(record.record_id, 7);
            assert_eq!(record.object_references, [13, 10, 16, 14, 15]);
        }
        let wire = json::to_value(&records).expect("stored edge records");
        for (row, (byte, sense)) in wire.as_array().expect("record array").iter().zip([
            ("01", 1),
            ("02", -1),
            ("21", 1),
            ("22", -1),
            ("25", 1),
            ("29", 1),
            ("2a", -1),
        ]) {
            assert_eq!(
                row["tail"],
                cadmpeg_core::json!({"sense": sense, "bytes": byte})
            );
        }
        assert_eq!(
            json::from_value::<Vec<super::CatiaE5EdgeRecord>>(wire).expect("load exact tails"),
            records
        );
    }

    #[test]
    fn delayed_first_record_keeps_the_exact_entity_quota_and_order() {
        let mut bytes = Vec::new();
        append_e5_record(&mut bytes, 0xc0, 11, &[0; 64]);
        let first_offset = bytes.len();
        bytes.extend(frame(&[0x21], 7));
        let second_offset = bytes.len();
        bytes.extend(frame(&[0x22], 9));
        assert!(crate::test_support::with_entity_limit(1, |ctx| derive(ctx, &bytes)).is_err());
        let admitted = crate::test_support::with_entity_limit(2, |ctx| derive(ctx, &bytes))
            .expect("both stored records fit the entity quota");
        assert_eq!(admitted.len(), 2);
        assert_eq!(admitted[0].record_id, 7);
        assert_eq!(admitted[1].record_id, 9);
        assert_eq!(
            admitted[0].byte_offset,
            cadmpeg_core::decode::u64_from_index(first_offset)
        );
        assert_eq!(
            admitted[1].byte_offset,
            cadmpeg_core::decode::u64_from_index(second_offset)
        );
        assert!(
            crate::test_support::with_entity_limit(0, |ctx| derive(ctx, &[]))
                .expect("no edge needs no entity quota")
                .is_empty()
        );
    }

    #[test]
    fn framed_payload_does_not_supply_an_embedded_edge_record() {
        let fake = frame(&[0x21], 7);
        let mut bytes = Vec::new();
        append_e5_record(&mut bytes, 0xc0, 8, &fake);
        let edge_offset = bytes.len();
        bytes.extend(frame(&[0x22], 9));
        let records = crate::test_support::with_service_context(|ctx| derive(ctx, &bytes))
            .expect("bounded physical records");
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].record_id, 9);
        assert_eq!(
            records[0].byte_offset,
            cadmpeg_core::decode::u64_from_index(edge_offset)
        );
    }
}
