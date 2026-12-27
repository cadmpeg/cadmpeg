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
