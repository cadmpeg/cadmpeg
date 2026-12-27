// SPDX-License-Identifier: Apache-2.0
//! The bytes of a written Stanford PLY file.

use cadmpeg_core::CodecError;
use cadmpeg_ir::math::Point3;
use cadmpeg_mesh::{single, Mesh};

fn joined(meshes: &[Mesh]) -> Result<Mesh, CodecError> {
    let mut whole = Mesh::default();
    for mesh in meshes {
        whole.append(mesh)?;
    }
    Ok(whole)
}

pub(crate) fn write(meshes: &[Mesh]) -> Result<Vec<u8>, CodecError> {
    let whole = joined(meshes)?;
    let mut bytes = format!(
        "ply\nformat binary_little_endian 1.0\ncomment cadmpeg, millimetres\n\
         element vertex {}\nproperty float x\nproperty float y\nproperty float z\n\
         element face {}\nproperty list uchar uint vertex_indices\nend_header\n",
        whole.positions.len(),
        whole.triangles.len()
    )
    .into_bytes();
    for Point3 { x, y, z } in &whole.positions {
        for value in [x, y, z] {
            bytes.extend_from_slice(&single(*value)?);
        }
    }
    for corners in &whole.triangles {
        bytes.push(3);
        for corner in corners {
            bytes.extend_from_slice(&corner.to_le_bytes());
        }
    }
    Ok(bytes)
}
