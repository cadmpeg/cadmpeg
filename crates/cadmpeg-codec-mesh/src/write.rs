// SPDX-License-Identifier: Apache-2.0
//! The bytes of the written mesh formats.

use std::fmt::Write as _;
use std::io::{Cursor, Write as _};

use cadmpeg_core::convert::f32_from_f64;
use cadmpeg_core::xml::{push_xml, XmlPlace};
use cadmpeg_core::CodecError;
use cadmpeg_ir::math::Point3;

use crate::mesh::{unit_normal, Mesh};

fn single(value: f64) -> Result<[u8; 4], CodecError> {
    f32_from_f64(value)
        .map(f32::to_le_bytes)
        .ok_or_else(|| CodecError::InvalidInput("a coordinate exceeds the f32 range".to_owned()))
}

fn count(total: usize) -> Result<u32, CodecError> {
    u32::try_from(total)
        .map_err(|_| CodecError::NotImplemented("the mesh exceeds the u32 range".to_owned()))
}

fn joined(meshes: &[Mesh]) -> Result<Mesh, CodecError> {
    let mut whole = Mesh::default();
    for mesh in meshes {
        whole.append(mesh)?;
    }
    Ok(whole)
}

pub(crate) fn stl_binary(meshes: &[Mesh]) -> Result<Vec<u8>, CodecError> {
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

fn one_line(name: Option<&String>, fallback: usize) -> String {
    let name: String = name
        .map(|name| name.split_whitespace().collect::<Vec<_>>().join(" "))
        .unwrap_or_default();
    if name.is_empty() {
        format!("mesh{}", fallback + 1)
    } else {
        name
    }
}

macro_rules! put {
    ($out:expr, $($text:tt)*) => {
        // discarded-value: writing to a String cannot fail.
        let _ = writeln!($out, $($text)*);
    };
}

pub(crate) fn stl_ascii(meshes: &[Mesh]) -> Vec<u8> {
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

pub(crate) fn obj(meshes: &[Mesh]) -> Vec<u8> {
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

pub(crate) fn off(meshes: &[Mesh]) -> Vec<u8> {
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

pub(crate) fn ply(meshes: &[Mesh]) -> Result<Vec<u8>, CodecError> {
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

const CONTENT_TYPES: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
<Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\">\
<Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/>\
<Default Extension=\"model\" ContentType=\"application/vnd.ms-package.3dmanufacturing-3dmodel+xml\"/>\
</Types>\n";

const RELATIONSHIPS: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">\
<Relationship Target=\"/3D/3dmodel.model\" Id=\"rel0\" \
Type=\"http://schemas.microsoft.com/3dmanufacturing/2013/01/3dmodel\"/></Relationships>\n";

pub(crate) fn threemf(meshes: &[Mesh]) -> Result<Vec<u8>, CodecError> {
    let mut model = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <model unit=\"millimeter\" xml:lang=\"en-US\" \
         xmlns=\"http://schemas.microsoft.com/3dmanufacturing/core/2015/02\">\n\
         <metadata name=\"Application\">cadmpeg</metadata>\n<resources>\n",
    );
    for (at, mesh) in meshes.iter().enumerate() {
        let mut name = String::new();
        push_xml(
            &mut name,
            &one_line(mesh.name.as_ref(), at),
            XmlPlace::Attribute,
        );
        put!(
            model,
            "<object id=\"{}\" type=\"model\" name=\"{name}\"><mesh><vertices>",
            at + 1
        );
        for Point3 { x, y, z } in &mesh.positions {
            put!(model, "<vertex x=\"{x}\" y=\"{y}\" z=\"{z}\"/>");
        }
        model.push_str("</vertices><triangles>\n");
        for [a, b, c] in &mesh.triangles {
            put!(model, "<triangle v1=\"{a}\" v2=\"{b}\" v3=\"{c}\"/>");
        }
        model.push_str("</triangles></mesh></object>\n");
    }
    model.push_str("</resources>\n<build>\n");
    for at in 1..=meshes.len() {
        put!(model, "<item objectid=\"{at}\"/>");
    }
    model.push_str("</build>\n</model>\n");
    let mut archive = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let options = cadmpeg_container::member_options(zip::CompressionMethod::Deflated);
    for (name, text) in [
        ("[Content_Types].xml", CONTENT_TYPES),
        ("_rels/.rels", RELATIONSHIPS),
        ("3D/3dmodel.model", &model),
    ] {
        archive
            .start_file(name, options)
            .map_err(CodecError::malformed)?;
        archive.write_all(text.as_bytes())?;
    }
    Ok(archive
        .finish()
        .map_err(CodecError::malformed)?
        .into_inner())
}
