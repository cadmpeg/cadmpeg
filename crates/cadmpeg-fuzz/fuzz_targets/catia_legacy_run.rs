// SPDX-License-Identifier: Apache-2.0
//! Fuzz target for CATIA legacy object run parsing and restatement.
//! No input may panic.

#![no_main]

use cadmpeg_codec_catia::fuzz::legacy_run;
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    legacy_run(data);
});
