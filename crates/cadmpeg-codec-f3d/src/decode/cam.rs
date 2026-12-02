// SPDX-License-Identifier: Apache-2.0
//! Native CAM document capture.

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::native::bytes::NativeBytes;
use cadmpeg_ir::CadIr;
use serde::Serialize;

use crate::container::ContainerScan;

const TOOL_DOCUMENT: &str = "Toolpath[Active]/Iron.Document/theIronDoc.irondoc";

#[derive(Serialize)]
struct CamToolDocument<'a> {
    id: String,
    stream: &'a str,
    bytes: NativeBytes<&'a [u8]>,
}

pub(super) fn capture(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan<'_>,
    ir: &mut CadIr,
) -> Result<(), CodecError> {
    let Some(view) = scan.entry_view(TOOL_DOCUMENT) else {
        return Ok(());
    };
    ir.native
        .namespace_mut(cadmpeg_ir::codec_id!("f3d"))
        .set_arena(
            ctx,
            "cam_tool_documents",
            &[CamToolDocument {
                id: crate::ids::native_scoped_id(TOOL_DOCUMENT, "cam-tool-document", 0),
                stream: TOOL_DOCUMENT,
                bytes: NativeBytes::new(view.window()),
            }],
        )?;
    Ok(())
}
