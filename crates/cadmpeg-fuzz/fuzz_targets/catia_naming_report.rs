// SPDX-License-Identifier: Apache-2.0
//! Fuzz target for CATIA naming report parsing.
//! No input may panic.

#![no_main]

use cadmpeg_codec_catia::fuzz::naming_report;
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    naming_report(data);
});
