// SPDX-License-Identifier: Apache-2.0
//! Fuzz the framing of the solved records of a binary ACIS or ASM stream.

#![no_main]

use cadmpeg_asm::kernel_header::BinaryHeader;
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let Some(header) = BinaryHeader::parse(data) else {
        return;
    };
    let Some(start) = header.record_stream_start(data) else {
        return;
    };
    let arena = DecodeArena::new();
    let Ok((ctx, _)) = DecodeContext::from_root_bytes(data, &arena, &DecodePolicy::service())
    else {
        return;
    };
    if let Ok(solved) = cadmpeg_asm::sab::frame_solved(&ctx, data, start, &header) {
        drop(solved.refuse_trailing(data, header.width));
    }
    let _ = ctx.finish_session();
});
