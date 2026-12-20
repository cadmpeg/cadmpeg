// SPDX-License-Identifier: Apache-2.0
//! Fuzz target for the SolidWorks host of the shared XT stream driver.
//! No input may panic.

#![no_main]

use cadmpeg_codec_sldprt::fuzz::xt_stream;
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| drop(xt_stream(data)));
