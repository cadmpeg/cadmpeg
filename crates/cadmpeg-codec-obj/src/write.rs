// SPDX-License-Identifier: Apache-2.0
//! The bytes of a written Wavefront OBJ file.

use std::fmt::Write as _;

use cadmpeg_ir::math::Point3;
use cadmpeg_mesh::{one_line, Mesh};

macro_rules! put {
    ($out:expr, $($text:tt)*) => {
        writeln!($out, $($text)*).unwrap_or_default();
    };
}

pub(crate) fn write(meshes: &[Mesh]) -> Vec<u8> {
    let mut out = String::from("# cadmpeg, millimetres\n");
    let mut base = 1_u64;
    for (at, mesh) in meshes.iter().enumerate() {
        put!(out, "o {}", one_line(mesh.name.as_ref(), at));
        for Point3 { x, y, z } in &mesh.positions {
            put!(out, "v {x} {y} {z}");
        }
        for corners in &mesh.triangles {
            let [a, b, c] = corners.map(|corner| base + u64::from(corner));
            put!(out, "f {a} {b} {c}");
        }
        base += cadmpeg_core::decode::u64_from_index(mesh.positions.len());
    }
    out.into_bytes()
}
