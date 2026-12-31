// SPDX-License-Identifier: Apache-2.0
//! Uses an eight-byte prefix to construct non-default STEP header fields,
//! parses the remaining bytes as `CadIr` JSON, and runs the STEP encoder. Parse
//! and export errors are expected; panics are failures.

#![no_main]

use std::io::Cursor;

use cadmpeg_codec_step::{StepCodec, StepSchema, StepWriteOptions};
use cadmpeg_ir::codec::write::{target::TargetRequest, EncodeInput, Encoder};
use cadmpeg_ir::CadIr;
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    if data.len() < 8 {
        return;
    }

    let json_bytes = &data[8..];
    let s = match std::str::from_utf8(json_bytes) {
        Ok(s) => s,
        Err(_) => return,
    };

    let ir = match CadIr::from_json(s) {
        Ok(ir) => ir,
        Err(_) => return,
    };

    let options = StepWriteOptions {
        product_name: format!("Product {}", data[0]),
        author: format!("Author {}", data[1]),
        organization: format!("Org {}", data[2]),
        timestamp: Some(format!(
            "2024-01-{:02}T{:02}:00:00",
            (data[3] % 28) + 1,
            data[4] % 24
        )),
        originating_system: format!("System {}", data[5]),
        file_description: Vec::new(),
        preserve_source_product_ids: data[6] & 1 != 0,
        region_shells: Vec::new(),
        add_periodic_seams: false,
        ..StepWriteOptions::default()
    };

    let mut out = Cursor::new(Vec::new());
    let _ = StepCodec { options }
        .plan(
            EncodeInput::new(&ir, None).with_target(TargetRequest::Explicit(
                StepSchema::Ap214.descriptor().id.as_str(),
            )),
        )
        .and_then(|plan| plan.write_to(&mut out));
});
