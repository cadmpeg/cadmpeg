// SPDX-License-Identifier: Apache-2.0
//! Fuzz target for binary ACIS header and solved-partition parsing.

#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let Some(header) = cadmpeg_asm::acis_header::parse(data) else {
        return;
    };
    std::hint::black_box(header.record_stream_start(data));
    std::hint::black_box(header.solved_record_limit(data));
});
