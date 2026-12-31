// SPDX-License-Identifier: Apache-2.0
//! Fuzz the shared ISO 32000 PDF reader (`cadmpeg-pdf`) directly.

#![no_main]

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_pdf::{detect_pdf, extract_3d_document, Target3dFormat};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let Ok((ctx, root)) = DecodeContext::from_root_bytes(data, &arena, &policy) else {
        return;
    };
    let _ = detect_pdf(&ctx, root, Target3dFormat::Prc, |b| b.starts_with(b"PRC"));
    if let Ok(document) = extract_3d_document(
        &ctx,
        root,
        Target3dFormat::Prc,
        |b| b.starts_with(b"PRC"),
        |b| b.starts_with(b"U3D\0"),
    ) {
        for view in &document.views {
            let _ = view.to_view_camera();
            let _ = view.to_view_section();
        }
    }
    let _ = ctx.finish_session();
});
