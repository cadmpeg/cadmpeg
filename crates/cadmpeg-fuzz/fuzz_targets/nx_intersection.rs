// SPDX-License-Identifier: Apache-2.0
//! Fuzz target for NX surface-intersection chart decoding.
//! No input may panic.

#![no_main]

use cadmpeg_codec_nx::fuzz::{xt_kind, xt_layout};
use cadmpeg_parasolid::xt::carrier::intersection::ChartPointLayout;
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    cadmpeg_fuzz::xt::intersection(data, xt_layout(), xt_kind(data), ChartPointLayout::Xyz3);
});
