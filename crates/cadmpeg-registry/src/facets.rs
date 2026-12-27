// SPDX-License-Identifier: Apache-2.0
//! Faceted boundary representation for documents that hold only meshes.

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::CadIr;

use crate::Format;

/// Whether a file of this format states exact faces and shows no mesh to a
/// reader that expects a solid.
fn needs_faces(format: Format) -> bool {
    matches!(
        format.name().as_str(),
        "step" | "iges" | "fcstd" | "rhino" | "xt" | "solidcraft"
    )
}

/// The document with plane faces, each for a connected set of triangles in one
/// plane, where `ir` holds meshes
/// and no body and `target` states exact faces. `None` where the document is
/// written as it is.
///
/// # Errors
///
/// Returns a resource refusal, or the refusal of a mesh with an invalid
/// coordinate.
pub fn faceted_for(
    ctx: &DecodeContext<'_>,
    ir: &CadIr,
    target: Format,
) -> Result<Option<CadIr>, CodecError> {
    if !needs_faces(target) || !ir.geometry.bodies.is_empty() || ir.model.tessellations.is_empty() {
        return Ok(None);
    }
    cadmpeg_mesh::faceted(ctx, ir.clone()).map(Some)
}
