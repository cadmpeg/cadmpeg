// SPDX-License-Identifier: Apache-2.0
//! Fuzz target for NX NURBS curve extraction.
//!
//! Feeds arbitrary bytes through `cadmpeg_fuzz::xt::nurbs_curves` with the NX
//! layout profile and missing-tolerance sentinel to exercise NURBS curve
//! extraction from Parasolid streams. Contract: no input may panic.

#![no_main]

use cadmpeg_codec_nx::fuzz::xt_layout;
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    cadmpeg_fuzz::xt::nurbs_curves(data, xt_layout());
});
