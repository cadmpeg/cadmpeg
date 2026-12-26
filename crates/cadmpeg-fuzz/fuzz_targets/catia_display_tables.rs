// SPDX-License-Identifier: Apache-2.0
//! Fuzz target for CATIA display point table and compact mesh parsing.
//! No input may panic.

#![no_main]

use cadmpeg_codec_catia::fuzz::display_tables;
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    display_tables(data);
});
