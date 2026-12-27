// SPDX-License-Identifier: Apache-2.0
//! The meshes of a document as boundary representation.

use cadmpeg_core::decode::{u64_from_index, DecodeContext};
use cadmpeg_core::CodecError;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::products::ProductDefinition;
use cadmpeg_ir::report::loss::LossNote;

use crate::brep::{
    add_mesh_body, MeshBrepError, MeshBrepOptions, MeshInput, MAX_RECOGNIZED_TRIANGLES,
};
use crate::collect::collect;
use crate::history;
use crate::loss::MeshLossCode;

const OPTIONS: MeshBrepOptions = MeshBrepOptions {
    weld_tolerance_mm: 0.001,
    separate_bodies: true,
    recognize_curved: true,
};

/// What the boundary representation of a mesh holds beside its faces.
#[derive(Debug, Clone, Copy, Default)]
pub struct FacetOptions {
    /// Whether bodies whose walls run along one direction get a design history
    /// of an extrusion and cuts.
    pub history: bool,
}

/// A document with boundary representation in place of its meshes.
#[derive(Debug)]
pub struct Faceted {
    /// The document.
    pub ir: CadIr,
    /// What was recognized, and which meshes give no body.
    pub losses: Vec<LossNote>,
}

/// States the meshes of `ir` as boundary representation: one plane face for
/// each connected set of triangles in one plane, one curved face for each patch
/// on a cylinder, cone, sphere or torus, a solid for each closed set of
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
pub fn faceted(
    ctx: &DecodeContext<'_>,
    mut ir: CadIr,
    options: FacetOptions,
) -> Result<Faceted, CodecError> {
    let meshes = collect(ctx, &ir)?.meshes;
    if meshes.is_empty()
        || !ir
            .model
            .product_definitions
            .iter()
            .any(ProductDefinition::is_root)
    {
        return Ok(Faceted {
            ir,
            losses: Vec::new(),
        });
    }
    ir.model.tessellations.clear();
    let mut owned = Vec::new();
    let mut losses = Vec::new();
    let mut curved = 0;
    for (at, mesh) in meshes.iter().enumerate() {
        ctx.charge_entities(u64_from_index(mesh.triangles.len()), "mesh facet")?;
        if mesh.triangles.len() > MAX_RECOGNIZED_TRIANGLES {
            losses.push(MeshLossCode::SourceShapeNotSearched.note(format!(
                "mesh {} has {} triangles, more than the {MAX_RECOGNIZED_TRIANGLES} that are searched for curved faces, and keeps plane faces",
                mesh.name.clone().unwrap_or_else(|| at.to_string()),
                mesh.triangles.len()
            )));
        }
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
                curved += added.curved_faces;
                owned.push(added.body);
                owned.extend(added.further_bodies);
            }
            Err(MeshBrepError::Empty | MeshBrepError::AllDegenerate | MeshBrepError::Collapsed) => {
                losses.push(MeshLossCode::SourceMeshSkipped.note(format!(
                    "mesh {} has no area and gives no body",
                    mesh.name.clone().unwrap_or_else(|| at.to_string())
                )));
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
    let mut features = 0;
    if options.history && ir.design.features.is_empty() && ir.design.scopes.is_empty() {
        let root = ir
            .model
            .product_definitions
            .iter()
            .find(|definition| definition.is_root())
            .map(|definition| definition.id.clone());
        if let Some(root) = root {
            features = history::state(&mut ir, &root)?;
        }
    }
    if curved + features > 0 {
        losses.push(MeshLossCode::SourceShapeRecognized.note(format!(
            "the mesh states triangles only; {curved} curved faces and {features} features were recognized from them"
        )));
    }
    ir.finalize();
    Ok(Faceted { ir, losses })
}

#[cfg(test)]
mod tests;
