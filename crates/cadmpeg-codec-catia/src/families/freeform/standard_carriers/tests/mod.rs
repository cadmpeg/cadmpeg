// SPDX-License-Identifier: Apache-2.0

use crate::test_support::test_b2::b2_frame;

fn a5_frame(class: u8, token: u8, payload: &[u8]) -> Vec<u8> {
    let mut out = vec![0xa5, 0x03, class];
    out.extend_from_slice(&u32::try_from(payload.len()).unwrap().to_le_bytes());
    out.push(token);
    out.extend_from_slice(payload);
    out
}

fn compact_ref(distance: u32) -> u8 {
    u8::try_from(distance * 4 + 1).expect("compact backward distance")
}

mod journal_bind;
mod offset_charts;
mod surface_decode;
