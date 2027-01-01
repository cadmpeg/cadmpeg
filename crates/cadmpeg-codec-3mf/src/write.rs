// SPDX-License-Identifier: Apache-2.0
//! The bytes of a written 3MF file.

use std::fmt::Write as _;
use std::io::{Cursor, Write as _};

use cadmpeg_core::xml::{has_no_form, push_xml, XmlPlace};
use cadmpeg_core::CodecError;
use cadmpeg_ir::math::Point3;
use cadmpeg_mesh::{one_line, Mesh};

macro_rules! put {
    ($out:expr, $($text:tt)*) => {
        writeln!($out, $($text)*).unwrap_or_default();
    };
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

pub(crate) fn write(meshes: &[Mesh]) -> Result<Vec<u8>, CodecError> {
    let mut model = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <model unit=\"millimeter\" xml:lang=\"en-US\" \
         xmlns=\"http://schemas.microsoft.com/3dmanufacturing/core/2015/02\">\n\
         <metadata name=\"Application\">cadmpeg</metadata>\n<resources>\n",
    );
    for (at, mesh) in meshes.iter().enumerate() {
        let mut name = String::new();
        let label = one_line(mesh.name.as_ref(), at).replace(has_no_form, "\u{fffd}");
        let dropped = push_xml(&mut name, &label, XmlPlace::Attribute);
        debug_assert!(!dropped, "each character of the label has a form");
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
