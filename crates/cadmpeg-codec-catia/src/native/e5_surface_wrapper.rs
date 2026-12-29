// SPDX-License-Identifier: Apache-2.0
//! Source class-`0xf1` surface wrappers and their tail words.

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use serde::{Deserialize, Serialize};

use crate::families::e5::graph::{self, E5FilletWrapper};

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

fn record(header: super::E5RecordHeader, parsed: E5FilletWrapper) -> CatiaE5SurfaceWrapperRecord {
    CatiaE5SurfaceWrapperRecord {
        id: header.id,
        byte_offset: header.byte_offset,
        byte_len: header.byte_len,
        record_id: header.record_id,
        references: parsed.references,
        kind: parsed.kind,
        flag: parsed.flag,
        scalar: parsed.scalar,
        sense0: parsed.sense0,
        sense1: parsed.sense1,
    }
}

pub(super) fn derive(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
) -> Result<Vec<CatiaE5SurfaceWrapperRecord>, CodecError> {
    super::derive_e5_records(
        ctx,
        bytes,
        "surface-wrapper",
        "admit CATIA E5 surface wrappers",
        |header, payload| {
            if header.class_word.to_le_bytes()[0] != 0xf1 {
                return None;
            }
            Some(record(header, graph::parse_e5_fillet_wrapper(payload)?))
        },
    )
}
