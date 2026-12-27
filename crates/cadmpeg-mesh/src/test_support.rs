// SPDX-License-Identifier: Apache-2.0
//! A box as a mesh and as a document.

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_core::dialect::DialectId;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::math::Point3;

use crate::{Mesh, Namespaces, ReadFile};

pub(crate) const DIALECT: DialectId = cadmpeg_core::dialect_id!("off:ascii");
pub(crate) const NAMESPACES: Namespaces = Namespaces {
    definition: cadmpeg_ir::identity_namespace!("off", "model", "product-definition"),
    mesh: cadmpeg_ir::identity_namespace!("off", "model", "mesh"),
};
pub(crate) const SIDES: [[u32; 4]; 6] = [
    [0, 3, 2, 1],
    [4, 5, 6, 7],
    [0, 1, 5, 4],
    [1, 2, 6, 5],
    [2, 3, 7, 6],
    [3, 0, 4, 7],
];

pub(crate) fn boxed(sides: &[[u32; 4]]) -> Mesh {
    let mut mesh = Mesh::named(Some("box".to_owned()));
    for z in [0.0, 10.0] {
        for [x, y] in [[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]] {
            mesh.push_vertex(Point3::new(x, y, z)).expect("a vertex");
        }
    }
    for side in sides {
        mesh.push_polygon(side);
    }
    mesh
}

pub(crate) fn within<T>(run: impl FnOnce(&DecodeContext<'_>) -> T) -> T {
    let arena = DecodeArena::new();
    let ctx = DecodeContext::for_loaded_input(&arena, &DecodePolicy::default(), 1024)
        .expect("admit input");
    run(&ctx)
}

/// The document that a codec states for one mesh.
pub(crate) fn document(mesh: Mesh) -> CadIr {
    let arena = DecodeArena::new();
    let (ctx, root) =
        DecodeContext::from_root_bytes(b"", &arena, &DecodePolicy::default()).expect("admit input");
    let mut file = ReadFile::new(DIALECT);
    file.meshes.push(mesh);
    crate::decode(&ctx, root, file, &NAMESPACES)
        .expect("state the mesh")
        .ir
}

pub(crate) fn faceted(ir: &CadIr) -> CadIr {
    within(|ctx| crate::faceted(ctx, ir.clone(), crate::FacetOptions::default()))
        .expect("facet mesh")
        .ir
}

pub(crate) fn shown(ir: &CadIr) -> Vec<Mesh> {
    within(|ctx| crate::collect::collect(ctx, ir))
        .expect("collect the shown meshes")
        .meshes
}

pub(crate) fn volume(mesh: &Mesh) -> f64 {
    mesh.triangles
        .iter()
        .map(|triangle| {
            let [a, b, c] = mesh
                .corners(*triangle)
                .map(|point| cadmpeg_ir::math::Vector3::new(point.x, point.y, point.z));
            a.dot(b.cross(c)) / 6.0
        })
        .sum()
}
