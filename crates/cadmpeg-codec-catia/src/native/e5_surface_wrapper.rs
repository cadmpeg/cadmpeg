// SPDX-License-Identifier: Apache-2.0
//! Source class-`0xf1` surface wrappers and their tail words.

use cadmpeg_core::decode::{u64_from_index, DecodeContext, View};
use cadmpeg_core::CodecError;
use serde::{Deserialize, Serialize};

use crate::families::e5::graph::{self, E5FilletWrapper};
use crate::layout::e5_record_frame as header;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct CatiaE5SurfaceWrapperRecord {
    pub(crate) id: String,
    byte_offset: u64,
    byte_len: u64,
    record_id: u32,
    references: [u32; 5],
    kind: u16,
    flag: u16,
    scalar: f64,
    sense0: i16,
    sense1: i16,
}

fn record(
    span: std::ops::Range<usize>,
    frame: &[u8],
    parsed: E5FilletWrapper,
) -> Option<CatiaE5SurfaceWrapperRecord> {
    Some(CatiaE5SurfaceWrapperRecord {
        id: format!("catia:e5:surface-wrapper#{}", span.start),
        byte_offset: u64_from_index(span.start),
        byte_len: u64_from_index(span.len()),
        record_id: View::u32_le_at(frame, header::RECORD_ID)?,
        references: parsed.references,
        kind: parsed.kind,
        flag: parsed.flag,
        scalar: parsed.scalar,
        sense0: parsed.sense0,
        sense1: parsed.sense1,
    })
}

fn records(bytes: &[u8]) -> impl Iterator<Item = CatiaE5SurfaceWrapperRecord> + '_ {
    crate::container::all_e5_record_spans(bytes).filter_map(|span| {
        let frame = bytes.get(span.clone())?;
        if frame.get(header::CLASS) != Some(&0xf1) {
            return None;
        }
        let parsed = graph::parse_e5_fillet_wrapper(frame.get(header::LEN..)?)?;
        record(span, frame, parsed)
    })
}

pub(super) fn derive(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
) -> Result<Vec<CatiaE5SurfaceWrapperRecord>, CodecError> {
    super::admit_records(
        ctx,
        records(bytes).map(Ok),
        "admit CATIA E5 surface wrappers",
    )
}

#[cfg(test)]
mod tests {
    use super::derive;
    use crate::test_support::test_e5::append_e5_record;
    use cadmpeg_core::serde_erase::json;

    fn wrapper_bytes() -> Vec<u8> {
        let mut payload = vec![0x85, 0x81, 0x82, 0x83, 0x84, 0x85];
        let mut tail = [0_u8; 28];
        tail[..2].copy_from_slice(&3_u16.to_le_bytes());
        tail[2..4].copy_from_slice(&7_u16.to_le_bytes());
        tail[4..12].copy_from_slice(&2.5_f64.to_le_bytes());
        tail[12..14].copy_from_slice(&1_i16.to_le_bytes());
        tail[14..16].copy_from_slice(&(-1_i16).to_le_bytes());
        payload.extend_from_slice(&tail);
        let mut bytes = Vec::new();
        append_e5_record(&mut bytes, 0xf1, 11, &payload);
        append_e5_record(&mut bytes, 0xc9, 1, &[0x80]);
        bytes
    }

    #[test]
    fn surface_wrapper_keeps_its_five_references_and_tail_words() {
        let bytes = wrapper_bytes();
        let records = crate::test_support::with_service_context(|ctx| derive(ctx, &bytes))
            .expect("bounded source records");
        assert_eq!(records.len(), 1);
        let record = &records[0];
        assert_eq!(record.id, "catia:e5:surface-wrapper#0");
        assert_eq!(record.record_id, 11);
        assert_eq!(record.references, [1, 2, 3, 4, 5]);
        assert_eq!(record.kind, 3);
        assert_eq!(record.flag, 7);
        assert_eq!(record.scalar, 2.5);
        assert_eq!(record.sense0, 1);
        assert_eq!(record.sense1, -1);
        let wire = json::to_value(&records).expect("stored wrapper");
        assert_eq!(
            json::from_value::<Vec<super::CatiaE5SurfaceWrapperRecord>>(wire)
                .expect("load wrapper"),
            records
        );
    }
}
