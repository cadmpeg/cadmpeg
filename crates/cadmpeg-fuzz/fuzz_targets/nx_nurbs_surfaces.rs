// SPDX-License-Identifier: Apache-2.0
//! Fuzz target for NX NURBS surface extraction.
//!
//! Feeds arbitrary bytes through `cadmpeg_fuzz::xt::nurbs_surfaces` with the NX
//! layout profile and missing-tolerance sentinel to exercise NURBS surface
//! extraction from Parasolid streams. Contract: no input may panic.

#![no_main]

use cadmpeg_codec_nx::fuzz::xt_layout;
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    cadmpeg_fuzz::xt::nurbs_surfaces(data, xt_layout());
});
