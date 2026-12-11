// SPDX-License-Identifier: Apache-2.0
//! Fuzz target for NX geometry surface extraction.
//!
//! Feeds arbitrary bytes through `cadmpeg_fuzz::xt::geometry_surfaces` with the
//! NX layout profile to exercise analytic surface extraction from Parasolid
//! streams. Contract: no input may panic.

#![no_main]

use cadmpeg_codec_nx::fuzz::xt_layout;
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    cadmpeg_fuzz::xt::geometry_surfaces(data, xt_layout());
});
