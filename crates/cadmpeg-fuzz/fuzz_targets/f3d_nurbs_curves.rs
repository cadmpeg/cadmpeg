// SPDX-License-Identifier: Apache-2.0
//! Fuzz target for F3D NURBS curve cache decoding.
//!
//! Feeds arbitrary bytes through `cadmpeg_asm::nurbs::core::final_curve_patch_layout`
//! to exercise NURBS binary parsing. Contract: no input may panic.

#![no_main]

use cadmpeg_asm::kernel_header::RefWidth;
use cadmpeg_asm::nurbs::core::final_curve_patch_layout;
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    for width in [RefWidth::Four, RefWidth::Eight] {
        let _ = final_curve_patch_layout(data, width);
    }
});
