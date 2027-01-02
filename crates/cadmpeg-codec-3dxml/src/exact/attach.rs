// SPDX-License-Identifier: Apache-2.0
//! Places the decode of one embedded part under the product definition that
//! holds its representation.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::BTreeMap;

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::{DecodeBody, Decoded};
use cadmpeg_ir::ids::{component, BodyId};
use cadmpeg_ir::math::{Aabb3, Point3};
use cadmpeg_ir::tessellation::Meshed;
use cadmpeg_ir::{CadIr, SourceFidelity};

use crate::xml_util::increment_u64;

/// The identity namespace of the part decoder.
const PART_NAMESPACE: &str = "catia";

/// What one part added to the model.
#[derive(Debug)]
pub(super) struct Attached {
    pub(super) bodies: Vec<BodyId>,
    /// The bounds of the part's vertices; empty where it has none.
    pub(super) vertices: Aabb3,
    pub(super) report: DecodeBody,
}

/// `text` in the document that places the part: `key` heads the scope of every
/// identity of the part (without `@`, since the part joins an embedded
/// definition rather than a `File` definition of its own), so that two parts
/// do not share one.
fn scoped(key: &str, text: &str) -> Option<String> {
    text.strip_prefix(PART_NAMESPACE)?.strip_prefix(':')?;
    let (nested, alone) = component::split(text);
    let rest = alone.strip_prefix(PART_NAMESPACE)?.strip_prefix(':')?;
    match nested {
        Some(nested) => Some(format!("{PART_NAMESPACE}:{key}/{nested}/{rest}")),
        None => Some(format!("{PART_NAMESPACE}:{key}/{rest}")),
    }
}

/// Moves the records of `part` to `ir`. The root definition of the part is the
/// definition `owner` of the document, which takes the part's bodies.
pub(super) fn attach(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    fidelity: &mut SourceFidelity,
    mut part: Decoded,
    owner: usize,
    key: &str,
) -> Result<Attached, CodecError> {
    let definition = ir
        .model
        .product_definitions
        .get(owner)
        .map(|definition| definition.id.as_str().to_owned())
        .ok_or_else(|| CodecError::malformed("3DXML part owner is not a definition"))?;
    let roots: Vec<String> = part
        .ir
        .model
        .product_definitions
        .iter()
        .filter(|definition| definition.is_root())
        .map(|definition| definition.id.as_str().to_owned())
        .collect();
    let identity = |id: &str| {
        if roots.iter().any(|root| root == id) {
            Some(definition.clone())
        } else {
            scoped(key, id)
        }
    };
    let stream = |name: &str| {
        Some(scoped(key, name).unwrap_or_else(|| format!("{PART_NAMESPACE}:{key}/{name}")))
    };
    part = part.rescoped(ctx, &identity, &stream)?;
    // Drop only the duplicate definition record; keep the part's design scope
    // that shares the definition id.
    part.ir
        .model
        .product_definitions
        .retain(|item| item.id.as_str() != definition);

    let tolerances = part
        .ir
        .has_transferred_geometry()
        .then_some(part.ir.tolerances);
    let bodies: Vec<BodyId> = part
        .ir
        .geometry
        .bodies
        .iter()
        .map(|body| body.id.clone())
        .collect();
    let points: BTreeMap<&str, Point3> = part
        .ir
        .geometry
        .points
        .iter()
        .map(|point| (point.id.as_str(), Point3::from(point.position())))
        .collect();
    let vertices = Aabb3::from_finite_points(
        part.ir
            .geometry
            .vertices
            .iter()
            .filter_map(|vertex| points.get(vertex.point.as_str()).copied()),
    );

    let first = !ir.has_transferred_geometry();
    let report = part.append_to(ir, fidelity, None)?;
    if let (true, Some(tolerances)) = (first, tolerances) {
        ir.tolerances = tolerances;
    }
    if let Some(definition) = ir.model.product_definitions.get_mut(owner) {
        definition.bodies.extend(bodies.iter().cloned());
    }
    Ok(Attached {
        bodies,
        vertices,
        report,
    })
}

/// The slack between a mesh and the vertices of the body it displays.
fn slack(mesh: Aabb3) -> f64 {
    (mesh.diagonal() * 0.01).max(0.1)
}

/// Whether the vertices of the exact geometry lie within the bounds of the
/// mesh. Curved faces reach past their vertices, so the mesh may be larger.
pub(super) fn agrees(vertices: Aabb3, mesh: Aabb3) -> bool {
    if vertices.is_empty() || mesh.is_empty() {
        return true;
    }
    let slack = slack(mesh);
    (0..3).all(|axis| {
        vertices.min[axis] >= mesh.min[axis] - slack && vertices.max[axis] <= mesh.max[axis] + slack
    })
}

/// Computes mesh bounds for every definition in `placed` in one pass and
/// rebinds plain `Meshed::Definition` meshes that agree with their exact
/// vertices to `Meshed::Body` (for a single body) or `Meshed::Display` (for
/// multiple bodies). Meshes that carry a name, colour, or visibility keep
/// `Meshed::Definition` so those properties are not lost. Returns the number
/// of definitions whose mesh lies outside the exact vertices.
pub(super) fn bind_display_meshes(ir: &mut CadIr, placed: &BTreeMap<usize, super::Placed>) -> u64 {
    if placed.is_empty() || ir.model.tessellations.is_empty() {
        return 0;
    }
    let mut owners: BTreeMap<&str, (&cadmpeg_ir::ids::ProductDefinitionId, &super::Placed, Aabb3)> =
        BTreeMap::new();
    for (&owner, definition) in placed {
        if let Some(def) = ir.model.product_definitions.get(owner) {
            owners.insert(def.id.as_str(), (&def.id, definition, Aabb3::EMPTY));
        }
    }
    if owners.is_empty() {
        return 0;
    }
    for tessellation in &ir.model.tessellations {
        if let Meshed::Definition { definition: id, .. } = &tessellation.of {
            if let Some((_, _, bounds)) = owners.get_mut(id.as_str()) {
                tessellation.visit_vertices(|point| {
                    let point = Point3::from(point);
                    if point.is_finite() {
                        bounds.include(point);
                    }
                });
            }
        }
    }
    let mut disagreeing = 0_u64;
    let mut targets: BTreeMap<&str, Meshed> = BTreeMap::new();
    for (id, (def_id, definition, mesh)) in owners {
        if mesh.is_empty() {
            continue;
        }
        if agrees(definition.vertices.unwrap_or(Aabb3::EMPTY), mesh) {
            let of = match definition.bodies.as_slice() {
                [body] => Meshed::Body {
                    body: body.clone(),
                    faces: Vec::new(),
                },
                _ => Meshed::Display {
                    definition: def_id.clone(),
                },
            };
            targets.insert(id, of);
        } else {
            increment_u64(&mut disagreeing);
        }
    }
    if !targets.is_empty() {
        for tessellation in &mut ir.model.tessellations {
            let target = match &tessellation.of {
                Meshed::Definition {
                    definition: id,
                    name: None,
                    color: None,
                    visible: None,
                } => targets.get(id.as_str()),
                _ => None,
            };
            if let Some(of) = target {
                tessellation.set_of(of.clone());
            }
        }
    }
    disagreeing
}
