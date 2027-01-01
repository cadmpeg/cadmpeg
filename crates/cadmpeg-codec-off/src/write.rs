// SPDX-License-Identifier: Apache-2.0
//! The bytes of a written OFF file.

use std::fmt::Write as _;

use cadmpeg_ir::math::Point3;
use cadmpeg_mesh::Mesh;

macro_rules! put {
    ($out:expr, $($text:tt)*) => {
        writeln!($out, $($text)*).unwrap_or_default();
    };
}

pub(crate) fn write(meshes: &[Mesh]) -> Vec<u8> {
    let vertices: usize = meshes.iter().map(|mesh| mesh.positions.len()).sum();
    let faces: usize = meshes.iter().map(|mesh| mesh.triangles.len()).sum();
    let mut out = format!("OFF\n{vertices} {faces} 0\n");
    for Point3 { x, y, z } in meshes.iter().flat_map(|mesh| &mesh.positions) {
        put!(out, "{x} {y} {z}");
    }
    let mut base = 0_u64;
    for mesh in meshes {
        for corners in &mesh.triangles {
            let [a, b, c] = corners.map(|corner| base + u64::from(corner));
            put!(out, "3 {a} {b} {c}");
        }
        base += cadmpeg_core::decode::u64_from_index(mesh.positions.len());
    }
    out.into_bytes()
}
