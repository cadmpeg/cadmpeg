// SPDX-License-Identifier: Apache-2.0
//! The meshes of a document as boundary representation.

use cadmpeg_core::decode::{u64_from_index, DecodeContext};
use cadmpeg_core::CodecError;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::products::ProductDefinition;

use crate::brep::{add_mesh_body, MeshBrepError, MeshBrepOptions, MeshInput};
use crate::collect::collect;

const OPTIONS: MeshBrepOptions = MeshBrepOptions {
    weld_tolerance_mm: 0.001,
    separate_bodies: true,
    recognize_curved: true,
};

/// States the meshes of `ir` as boundary representation: one plane face for
/// each connected set of triangles in one plane, a solid for each closed set of
/// faces, and a sheet for each open one.
///
/// The result holds one root definition that owns the bodies, and no mesh. A
/// document whose root definition is absent, or which shows no mesh, is
/// returned unchanged. A mesh without an area gives no body.
///
/// # Errors
///
/// Returns a resource refusal, or the refusal of a mesh with an invalid
/// coordinate.
pub fn faceted(ctx: &DecodeContext<'_>, mut ir: CadIr) -> Result<CadIr, CodecError> {
    let meshes = collect(ctx, &ir)?.meshes;
    if meshes.is_empty()
        || !ir
            .model
            .product_definitions
            .iter()
            .any(ProductDefinition::is_root)
    {
        return Ok(ir);
    }
    ir.model.tessellations.clear();
    let mut owned = Vec::new();
    for (at, mesh) in meshes.iter().enumerate() {
        ctx.charge_entities(u64_from_index(mesh.triangles.len()), "mesh facet")?;
        let positions: Vec<[f64; 3]> = mesh
            .positions
            .iter()
            .map(|point| [point.x, point.y, point.z])
            .collect();
        let input = MeshInput {
            namespace: ["mesh", "facet"],
            scope: &at.to_string(),
            name: mesh.name.as_deref(),
            color: None,
            positions: &positions,
            triangles: &mesh.triangles,
            groups: None,
        };
        match add_mesh_body(&mut ir, &input, OPTIONS) {
            Ok(added) => {
                owned.push(added.body);
                owned.extend(added.further_bodies);
            }
            Err(MeshBrepError::Empty | MeshBrepError::AllDegenerate | MeshBrepError::Collapsed) => {
            }
            Err(error) => return Err(error.into()),
        }
    }
    if let Some(root) = ir
        .model
        .product_definitions
        .iter_mut()
        .find(|definition| definition.is_root())
    {
        root.bodies.extend(owned);
    }
    ir.finalize();
    Ok(ir)
}

#[cfg(test)]
mod tests;
