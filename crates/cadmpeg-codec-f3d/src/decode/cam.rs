// SPDX-License-Identifier: Apache-2.0
//! Native CAM document capture.

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_f3d_native::records::cam::CamToolDocument;
use cadmpeg_ir::native::bytes::NativeBytes;
use cadmpeg_ir::native::NativeToken;
use cadmpeg_ir::CadIr;

use crate::container::ContainerScan;

pub(super) fn capture(
    ctx: &DecodeContext<'_>,
    token: NativeToken,
    scan: &ContainerScan<'_>,
    ir: &mut CadIr,
) -> Result<(), CodecError> {
    let mut documents = Vec::new();
    for entry in &scan.entries {
        if !entry.name.ends_with("/Iron.Document/theIronDoc.irondoc") {
            continue;
        }
        let Some(view) = scan.entry_view(&entry.name) else {
            continue;
        };
        documents.push(CamToolDocument {
            id: cadmpeg_f3d_native::ids::native_scoped_id(&entry.name, "cam-tool-document", 0),
            stream: entry.name.clone(),
            bytes: NativeBytes::new(view.window()),
        });
    }
    if !documents.is_empty() {
        ir.native
            .own_mut(token)
            .set_arena(ctx, "cam_tool_documents", &documents)?;
    }
    Ok(())
}
