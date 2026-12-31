// SPDX-License-Identifier: Apache-2.0
//! Fuzz the native-binary Parasolid rewrite and the neutral node reader on
//! its output.

#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    if let Ok(stream) = cadmpeg_parasolid::native::read(data) {
        drop(cadmpeg_parasolid::records::PrimaryRecords::read(
            &stream.binary,
        ));
    }
});
