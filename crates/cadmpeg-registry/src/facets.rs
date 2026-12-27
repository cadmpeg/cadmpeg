// SPDX-License-Identifier: Apache-2.0
//! Faceted boundary representation for documents that hold only meshes.

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::CadIr;
use cadmpeg_mesh::{FacetOptions, Faceted};

use crate::Format;

/// Whether a file of this format states exact faces and shows no mesh to a
/// reader that expects a solid.
fn needs_faces(format: Format) -> bool {
    matches!(
        format.name().as_str(),
        "step" | "iges" | "fcstd" | "rhino" | "xt" | "solidcraft"
    )
}

/// Whether the writer of this format states a history of extrusions and cuts.
fn holds_history(format: Format) -> bool {
    matches!(format.name().as_str(), "fcstd")
}

/// The document with plane and curved faces in place of its triangles, and
/// with a history where `target` holds one, where `ir` holds meshes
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
) -> Result<Option<Faceted>, CodecError> {
    if !needs_faces(target) || !ir.geometry.bodies.is_empty() || ir.model.tessellations.is_empty() {
        return Ok(None);
    }
    let options = FacetOptions {
        history: holds_history(target),
    };
    cadmpeg_mesh::faceted(ctx, ir.clone(), options).map(Some)
}
