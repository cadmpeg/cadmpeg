// SPDX-License-Identifier: Apache-2.0
//! The bytes of a written STL file.

use std::fmt::Write as _;

use cadmpeg_core::CodecError;
use cadmpeg_ir::math::Point3;
use cadmpeg_mesh::{count, one_line, single, unit_normal, Mesh};

macro_rules! put {
    ($out:expr, $($text:tt)*) => {
        writeln!($out, $($text)*).unwrap_or_default();
    };
}

pub(crate) fn binary(meshes: &[Mesh]) -> Result<Vec<u8>, CodecError> {
    let total = meshes.iter().map(|mesh| mesh.triangles.len()).sum();
    let mut bytes = Vec::with_capacity(84 + 50 * total);
    bytes.extend_from_slice(b"cadmpeg binary STL, millimetres");
    bytes.resize(80, b' ');
    bytes.extend_from_slice(&count(total)?.to_le_bytes());
    for mesh in meshes {
        for triangle in &mesh.triangles {
            let corners = mesh.corners(*triangle);
            for value in unit_normal(corners) {
                bytes.extend_from_slice(&single(value)?);
            }
            for Point3 { x, y, z } in corners {
                for value in [x, y, z] {
                    bytes.extend_from_slice(&single(value)?);
                }
            }
            bytes.extend_from_slice(&[0, 0]);
        }
    }
    Ok(bytes)
}

pub(crate) fn ascii(meshes: &[Mesh]) -> Vec<u8> {
    let mut out = String::new();
    for (at, mesh) in meshes.iter().enumerate() {
        let name = one_line(mesh.name.as_ref(), at);
        put!(out, "solid {name}");
        for triangle in &mesh.triangles {
            let corners = mesh.corners(*triangle);
            let [x, y, z] = unit_normal(corners);
            put!(out, "  facet normal {x} {y} {z}\n    outer loop");
            for Point3 { x, y, z } in corners {
                put!(out, "      vertex {x} {y} {z}");
            }
            put!(out, "    endloop\n  endfacet");
        }
        put!(out, "endsolid {name}");
    }
    out.into_bytes()
}
