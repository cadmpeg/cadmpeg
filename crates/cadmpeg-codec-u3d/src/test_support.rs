// SPDX-License-Identifier: Apache-2.0
//! Synthetic ECMA-363 U3D and 3D PDF fixtures for unit and integration tests.

use std::io::Write;

use flate2::write::ZlibEncoder;
use flate2::Compression;

use crate::u3d::{BLOCK_FILE_HEADER, PROFILE_DEFINED_UNITS, PROFILE_NO_COMPRESSION};

const ENCODING_UTF8: u32 = 106;

pub(crate) fn zlib_compress(data: &[u8]) -> Vec<u8> {
    let mut encoder = ZlibEncoder::new(Vec::new(), Compression::default());
    encoder.write_all(data).expect("zlib write");
    encoder.finish().expect("zlib finish")
}

pub(crate) fn push_u16(out: &mut Vec<u8>, value: u16) {
    out.extend_from_slice(&value.to_le_bytes());
}

pub(crate) fn push_i16(out: &mut Vec<u8>, value: i16) {
    out.extend_from_slice(&value.to_le_bytes());
}

pub(crate) fn push_u32(out: &mut Vec<u8>, value: u32) {
    out.extend_from_slice(&value.to_le_bytes());
}

pub(crate) fn push_u64(out: &mut Vec<u8>, value: u64) {
    out.extend_from_slice(&value.to_le_bytes());
}

pub(crate) fn push_f32(out: &mut Vec<u8>, value: f32) {
    out.extend_from_slice(&value.to_le_bytes());
}

pub(crate) fn push_f64(out: &mut Vec<u8>, value: f64) {
    out.extend_from_slice(&value.to_le_bytes());
}

pub(crate) fn push_u3d_string(out: &mut Vec<u8>, text: &str) {
    let len = u16::try_from(text.len()).expect("test string fits u16");
    push_u16(out, len);
    out.extend_from_slice(text.as_bytes());
}

pub(crate) fn pad4(out: &mut Vec<u8>) {
    let rem = out.len() % 4;
    if rem != 0 {
        out.resize(out.len() + (4 - rem), 0);
    }
}

pub(crate) fn build_block(block_type: u32, data: &[u8], meta: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    push_u32(&mut out, block_type);
    push_u32(&mut out, u32::try_from(data.len()).expect("data fits u32"));
    push_u32(&mut out, u32::try_from(meta.len()).expect("meta fits u32"));
    out.extend_from_slice(data);
    pad4(&mut out);
    out.extend_from_slice(meta);
    pad4(&mut out);
    out
}

pub(crate) fn build_metadata_section(pairs: &[(&str, &str)]) -> Vec<u8> {
    let mut meta = Vec::new();
    push_u32(
        &mut meta,
        u32::try_from(pairs.len()).expect("pair count fits u32"),
    );
    for &(key, val) in pairs {
        push_u32(&mut meta, 0); // string value
        push_u3d_string(&mut meta, key);
        push_u3d_string(&mut meta, val);
    }
    meta
}

pub(crate) fn build_u3d_file(
    profile_flags: u32,
    units_scaling_factor: Option<f64>,
    header_meta: &[u8],
    declaration_blocks: &[Vec<u8>],
    continuation_blocks: &[Vec<u8>],
) -> Vec<u8> {
    let mut profile = profile_flags;
    if units_scaling_factor.is_some() {
        profile |= PROFILE_DEFINED_UNITS;
    }

    let decl_body_len: usize = declaration_blocks.iter().map(Vec::len).sum();
    let cont_body_len: usize = continuation_blocks.iter().map(Vec::len).sum();
    let header_data_len: usize = if units_scaling_factor.is_some() {
        32
    } else {
        24
    };
    let padded_meta_len = (header_meta.len() + 3) & !3;
    let header_block_len = 12 + header_data_len + padded_meta_len;
    let declaration_size = u32::try_from(header_block_len + decl_body_len).expect("decl fits u32");
    let file_size = u64::try_from(header_block_len + decl_body_len + cont_body_len)
        .expect("file size fits u64");

    let mut hdr_data = Vec::with_capacity(header_data_len);
    push_i16(&mut hdr_data, 0);
    push_i16(&mut hdr_data, 0);
    push_u32(&mut hdr_data, profile);
    push_u32(&mut hdr_data, declaration_size);
    push_u64(&mut hdr_data, file_size);
    push_u32(&mut hdr_data, ENCODING_UTF8);
    if let Some(units) = units_scaling_factor {
        push_f64(&mut hdr_data, units);
    }

    let mut out = build_block(BLOCK_FILE_HEADER, &hdr_data, header_meta);
    for blk in declaration_blocks {
        out.extend_from_slice(blk);
    }
    for blk in continuation_blocks {
        out.extend_from_slice(blk);
    }
    out
}

pub(crate) fn build_minimal_u3d(no_compression: bool, units: Option<f64>) -> Vec<u8> {
    let flags = if no_compression {
        PROFILE_NO_COMPRESSION
    } else {
        0
    };
    build_u3d_file(flags, units, &[], &[], &[])
}

pub(crate) fn build_u3d_with_metadata(units: Option<f64>, pairs: &[(&str, &str)]) -> Vec<u8> {
    let meta = build_metadata_section(pairs);
    build_u3d_file(0, units, &meta, &[], &[])
}

pub(crate) fn build_modifier_chain(name: &str, chain_type: u32, children: &[Vec<u8>]) -> Vec<u8> {
    let mut data = Vec::new();
    push_u3d_string(&mut data, name);
    push_u32(&mut data, chain_type);
    push_u32(&mut data, 0); // no bounding sphere / AABB
    pad4(&mut data);
    push_u32(
        &mut data,
        u32::try_from(children.len()).expect("children fit u32"),
    );
    for child in children {
        data.extend_from_slice(child);
    }
    build_block(0xFFFF_FF14, &data, &[])
}

pub(crate) fn identity_matrix_with_translation(tx: f32, ty: f32, tz: f32) -> [f32; 16] {
    [
        1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, tx, ty, tz, 1.0,
    ]
}

pub(crate) fn build_group_node(name: &str, parent: &str, matrix: [f32; 16]) -> Vec<u8> {
    let mut data = Vec::new();
    push_u3d_string(&mut data, name);
    push_u32(&mut data, 1);
    push_u3d_string(&mut data, parent);
    for v in matrix {
        push_f32(&mut data, v);
    }
    build_block(0xFFFF_FF21, &data, &[])
}

pub(crate) fn build_model_node(
    name: &str,
    parent: &str,
    matrix: [f32; 16],
    resource: &str,
    visibility: u32,
) -> Vec<u8> {
    let mut data = Vec::new();
    push_u3d_string(&mut data, name);
    push_u32(&mut data, 1);
    push_u3d_string(&mut data, parent);
    for v in matrix {
        push_f32(&mut data, v);
    }
    push_u3d_string(&mut data, resource);
    push_u32(&mut data, visibility);
    build_block(0xFFFF_FF22, &data, &[])
}

pub(crate) fn build_clod_mesh_declaration(
    name: &str,
    face_count: u32,
    pos_count: u32,
    norm_count: u32,
    exclude_normals: bool,
) -> Vec<u8> {
    let mut data = Vec::new();
    push_u3d_string(&mut data, name);
    push_u32(&mut data, 0); // chain index
    push_u32(&mut data, u32::from(exclude_normals));
    push_u32(&mut data, face_count);
    push_u32(&mut data, pos_count);
    push_u32(&mut data, norm_count);
    push_u32(&mut data, 0); // diffuse
    push_u32(&mut data, 0); // specular
    push_u32(&mut data, 0); // texcoords
    push_u32(&mut data, 1); // shading count
    push_u32(&mut data, 0); // shading attributes
    push_u32(&mut data, 0); // texture layers
    push_u32(&mut data, 0); // original shading id
    push_u32(&mut data, pos_count); // min resolution
    push_u32(&mut data, pos_count); // max resolution
                                    // 44 bytes of quality/quantization/resource parameters
    data.extend_from_slice(&[0_u8; 44]);
    push_u32(&mut data, 0); // bone count
    build_block(0xFFFF_FF31, &data, &[])
}

pub(crate) fn build_clod_base_mesh_uncompressed(
    name: &str,
    positions: &[[f32; 3]],
    normals: &[[f32; 3]],
    faces: &[([u32; 3], Option<[u32; 3]>)],
) -> Vec<u8> {
    let mut data = Vec::new();
    push_u3d_string(&mut data, name);
    push_u32(&mut data, 0); // chain index
    push_u32(
        &mut data,
        u32::try_from(faces.len()).expect("faces fit u32"),
    );
    push_u32(
        &mut data,
        u32::try_from(positions.len()).expect("positions fit u32"),
    );
    push_u32(
        &mut data,
        u32::try_from(normals.len()).expect("normals fit u32"),
    );
    push_u32(&mut data, 0); // diffuse
    push_u32(&mut data, 0); // specular
    push_u32(&mut data, 0); // texcoords

    for &[x, y, z] in positions {
        push_f32(&mut data, x);
        push_f32(&mut data, y);
        push_f32(&mut data, z);
    }
    for &[nx, ny, nz] in normals {
        push_f32(&mut data, nx);
        push_f32(&mut data, ny);
        push_f32(&mut data, nz);
    }
    for &(pos_tri, norm_tri) in faces {
        push_u32(&mut data, 0); // shading_id
        for c in 0..3 {
            push_u32(&mut data, pos_tri[c]);
            if let Some(nt) = norm_tri {
                push_u32(&mut data, nt[c]);
            }
        }
    }
    build_block(0xFFFF_FF3B, &data, &[])
}

pub(crate) fn build_u3d_with_uncompressed_triangle(units: Option<f64>) -> Vec<u8> {
    let group = build_modifier_chain(
        "AssemblyGroup",
        0,
        &[build_group_node(
            "AssemblyGroup",
            "",
            identity_matrix_with_translation(10.0, 0.0, 0.0),
        )],
    );
    let model_node = build_modifier_chain(
        "TriModel",
        0,
        &[build_model_node(
            "TriModel",
            "AssemblyGroup",
            identity_matrix_with_translation(0.0, 5.0, 0.0),
            "TriMesh",
            3,
        )],
    );
    let mesh_decl = build_modifier_chain(
        "TriMesh",
        1,
        &[build_clod_mesh_declaration("TriMesh", 1, 3, 1, false)],
    );
    let base_mesh = build_clod_base_mesh_uncompressed(
        "TriMesh",
        &[[0.0, 0.0, 0.0], [10.0, 0.0, 0.0], [0.0, 10.0, 0.0]],
        &[[0.0, 0.0, 1.0]],
        &[([0, 1, 2], Some([0, 0, 0]))],
    );
    build_u3d_file(
        PROFILE_NO_COMPRESSION,
        units,
        &build_metadata_section(&[("Title", "TriangleTest")]),
        &[group, model_node, mesh_decl],
        &[base_mesh],
    )
}

pub(crate) fn build_u3d_with_compressed_and_pending_blocks() -> Vec<u8> {
    let mesh_decl = build_modifier_chain(
        "CompMesh",
        1,
        &[build_clod_mesh_declaration("CompMesh", 1, 3, 0, true)],
    );
    // Compressed mode base mesh (profile does NOT set PROFILE_NO_COMPRESSION).
    let mut base_data = Vec::new();
    push_u3d_string(&mut base_data, "CompMesh");
    push_u32(&mut base_data, 0);
    push_u32(&mut base_data, 1); // 1 base face (compressed)
    push_u32(&mut base_data, 3); // 3 base positions
    push_u32(&mut base_data, 0);
    push_u32(&mut base_data, 0);
    push_u32(&mut base_data, 0);
    push_u32(&mut base_data, 0);
    for &[x, y, z] in &[[0.0_f32, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]] {
        push_f32(&mut base_data, x);
        push_f32(&mut base_data, y);
        push_f32(&mut base_data, z);
    }
    base_data.extend_from_slice(&[0xaa, 0xbb, 0xcc, 0xdd]); // placeholder AC bytes
    let base_block = build_block(0xFFFF_FF3B, &base_data, &[]);

    let mut prog_data = Vec::new();
    push_u3d_string(&mut prog_data, "CompMesh");
    push_u32(&mut prog_data, 0);
    push_u32(&mut prog_data, 3);
    push_u32(&mut prog_data, 4);
    let prog_block = build_block(0xFFFF_FF3C, &prog_data, &[]);

    let mut pt_data = Vec::new();
    push_u3d_string(&mut pt_data, "CloudA");
    push_u32(&mut pt_data, 0);
    push_u32(&mut pt_data, 0);
    push_u32(&mut pt_data, 10);
    push_u32(&mut pt_data, 10);
    let pt_block = build_block(0xFFFF_FF36, &pt_data, &[]);

    let mut ln_data = Vec::new();
    push_u3d_string(&mut ln_data, "WireA");
    push_u32(&mut ln_data, 0);
    push_u32(&mut ln_data, 0);
    push_u32(&mut ln_data, 4);
    push_u32(&mut ln_data, 5);
    let ln_block = build_block(0xFFFF_FF37, &ln_data, &[]);

    let mut mat_data = Vec::new();
    push_u32(&mut mat_data, 1);
    push_u3d_string(&mut mat_data, "Steel");
    push_u32(&mut mat_data, 0);
    for _ in 0..3 {
        push_f32(&mut mat_data, 0.1);
    }
    for _ in 0..3 {
        push_f32(&mut mat_data, 0.6);
    }
    for _ in 0..3 {
        push_f32(&mut mat_data, 0.9);
    }
    for _ in 0..3 {
        push_f32(&mut mat_data, 0.0);
    }
    push_f32(&mut mat_data, 0.5);
    push_f32(&mut mat_data, 1.0);
    let mat_block = build_block(0xFFFF_FF54, &mat_data, &[]);

    let mut mod_data = Vec::new();
    push_u3d_string(&mut mod_data, "SubdivA");
    let mod_block = build_block(0xFFFF_FF42, &mod_data, &[]);

    let ext_block = build_block(0x0000_0105, &[1, 2, 3, 4], &[]);

    build_u3d_file(
        0,
        Some(0.001),
        &[],
        &[
            mesh_decl, pt_block, ln_block, mat_block, mod_block, ext_block,
        ],
        &[base_block, prog_block],
    )
}

pub(crate) fn build_3d_pdf_annotation(u3d: &[u8], flate: bool) -> Vec<u8> {
    let payload = if flate {
        zlib_compress(u3d)
    } else {
        u3d.to_vec()
    };
    let filter_entry = if flate { " /Filter /FlateDecode" } else { "" };
    let mut pdf = Vec::new();
    pdf.extend_from_slice(b"%PDF-1.7\n%\xe2\xe3\xcf\xd3\n");
    pdf.extend_from_slice(
        format!(
            "1 0 obj\n<< /Type /3D /Subtype /U3D{filter_entry} /Length {} >>\nstream\n",
            payload.len()
        )
        .as_bytes(),
    );
    pdf.extend_from_slice(&payload);
    pdf.extend_from_slice(b"\nendstream\nendobj\n");
    finish_pdf(&mut pdf);
    pdf
}

pub(crate) fn build_3d_pdf_embedded_file(u3d: &[u8]) -> Vec<u8> {
    let compressed = zlib_compress(u3d);
    let mut pdf = Vec::new();
    pdf.extend_from_slice(b"%PDF-1.7\n");
    pdf.extend_from_slice(
        format!(
            "5 0 obj\n<< /Type /EmbeddedFile /Filter /FlateDecode /Length {} >>\nstream\n",
            compressed.len()
        )
        .as_bytes(),
    );
    pdf.extend_from_slice(&compressed);
    pdf.extend_from_slice(b"\nendstream\nendobj\n");
    finish_pdf(&mut pdf);
    pdf
}

pub(crate) fn build_2d_pdf() -> Vec<u8> {
    b"%PDF-1.4\n1 0 obj\n<< /Length 14 >>\nstream\nBT /F1 12 Tf ET\nendstream\nendobj\n%%EOF\n"
        .to_vec()
}

pub(crate) fn build_3d_pdf_prc_only() -> Vec<u8> {
    let prc = build_minimal_prc_payload();
    let mut pdf = Vec::new();
    pdf.extend_from_slice(b"%PDF-1.7\n");
    pdf.extend_from_slice(
        format!(
            "1 0 obj\n<< /Type /3D /Subtype /PRC /Length {} >>\nstream\n",
            prc.len()
        )
        .as_bytes(),
    );
    pdf.extend_from_slice(&prc);
    pdf.extend_from_slice(b"\nendstream\nendobj\n%%EOF\n");
    pdf
}

/// Builds a synthetic PRC header prefix for mixed-payload and negative tests.
pub(crate) fn build_minimal_prc_payload() -> Vec<u8> {
    let mut prc = Vec::with_capacity(64);
    prc.extend_from_slice(b"PRC");
    push_u32(&mut prc, 8137);
    push_u32(&mut prc, 8137);
    prc.extend_from_slice(&[0_u8; 32]);
    push_u32(&mut prc, 1);
    push_u32(&mut prc, 64);
    prc
}

/// Joins PDF indirect object strings with a standard header, a cross-reference
/// table, and the EOF marker.
pub(crate) fn assemble_pdf(objects: &[Vec<u8>]) -> Vec<u8> {
    let mut pdf = Vec::new();
    pdf.extend_from_slice(b"%PDF-1.7\n%\xe2\xe3\xcf\xd3\n");
    for obj in objects {
        pdf.extend_from_slice(obj);
        if !obj.ends_with(b"\n") {
            pdf.push(b'\n');
        }
    }
    finish_pdf(&mut pdf);
    pdf
}

/// Appends a cross-reference table of every line that opens an indirect object.
fn finish_pdf(pdf: &mut Vec<u8>) {
    use std::fmt::Write as _;

    let mut table = String::from("xref\n0 1\n0000000000 65535 f \n");
    let mut offset = 0;
    for line in pdf.split_inclusive(|&byte| byte == b'\n') {
        let words: Vec<&str> = std::str::from_utf8(line)
            .map(|text| text.split_whitespace().collect())
            .unwrap_or_default();
        if let [number, generation, "obj"] = words.as_slice() {
            let generation: u16 = generation.parse().unwrap();
            write!(table, "{number} 1\n{offset:010} {generation:05} n \n").unwrap();
        }
        offset += line.len();
    }
    let start = pdf.len();
    pdf.extend_from_slice(table.as_bytes());
    pdf.extend_from_slice(format!("trailer\n<< >>\nstartxref\n{start}\n%%EOF\n").as_bytes());
}

/// Builds a PDF indirect object wrapping a dictionary string.
pub(crate) fn pdf_dict_obj(obj_num: u32, gen_num: u32, dict: &str) -> Vec<u8> {
    format!("{obj_num} {gen_num} obj\n{dict}\nendobj\n").into_bytes()
}

/// Builds a PDF indirect stream object carrying raw or `FlateDecode` bytes.
pub(crate) fn pdf_stream_obj(
    obj_num: u32,
    gen_num: u32,
    extra_entries: &str,
    payload: &[u8],
    flate: bool,
) -> Vec<u8> {
    let body = if flate {
        zlib_compress(payload)
    } else {
        payload.to_vec()
    };
    let filter = if flate { " /Filter /FlateDecode" } else { "" };
    let mut out = format!(
        "{obj_num} {gen_num} obj\n<< {extra_entries}{filter} /Length {} >>\nstream\n",
        body.len()
    )
    .into_bytes();
    out.extend_from_slice(&body);
    out.extend_from_slice(b"\nendstream\nendobj\n");
    out
}

/// Builds a two-occurrence review PDF object list with identical view display
/// names, distinct clipping planes, opposite visibility sets, and a graphic
/// callout on the first copy.
pub(crate) fn build_two_occurrence_review_objects(u3d_bytes: &[u8]) -> Vec<Vec<u8>> {
    vec![
        pdf_dict_obj(1, 0, "<< /Type /Catalog /Pages 2 0 R >>"),
        pdf_stream_obj(10, 0, "/Type /3D /Subtype /U3D", u3d_bytes, true),
        pdf_dict_obj(
            20,
            0,
            "<< /Type /3DNode /N (Bracket_Copy1) /V true /O 1.0 >>",
        ),
        pdf_dict_obj(
            21,
            0,
            "<< /Type /3DNode /N (Bracket_Copy2) /V false /O 0.0 >>",
        ),
        pdf_dict_obj(
            22,
            0,
            "<< /Type /3DNode /N (Bracket_Copy1) /V false /O 0.0 >>",
        ),
        pdf_dict_obj(
            23,
            0,
            "<< /Type /3DNode /N (Bracket_Copy2) /V true /O 1.0 >>",
        ),
        pdf_dict_obj(
            30,
            0,
            "<< /Type /3DCrossSection /C [20.0 0.0 0.0] /O [0.0 90.0 0.0] /PO 0.5 /IV true >>",
        ),
        pdf_dict_obj(
            31,
            0,
            "<< /Type /3DCrossSection /C [80.0 0.0 0.0] /O [0.0 90.0 0.0] /PO 0.5 /IV true >>",
        ),
        pdf_dict_obj(
            40,
            0,
            "<< /Type /3DView /XN (ReviewView) /IN (ReviewView) /C2W [1 0 0 0 1 0 0 0 1 20 0 100] /CO 100 /P << /Subtype /P /FOV 45 >> /NA [20 0 R 21 0 R] /SA [30 0 R] >>",
        ),
        pdf_dict_obj(
            41,
            0,
            "<< /Type /3DView /XN (ReviewView) /IN (ReviewView) /C2W [1 0 0 0 1 0 0 0 1 80 0 100] /CO 100 /P << /Subtype /P /FOV 45 >> /NA [22 0 R 23 0 R] /SA [31 0 R] >>",
        ),
        pdf_dict_obj(
            50,
            0,
            "<< /Type /Annot /Subtype /3D /NM (ReviewAnnot) /3DD 10 0 R /3DA << /A /PO /D /PI /TB true /NP false >> /3DV 40 0 R /3DVA [40 0 R 41 0 R] >>",
        ),
        pdf_dict_obj(
            60,
            0,
            "<< /Type /Annot /Subtype /FreeText /NM (CalloutCopy1) /Contents (POS 0.1 A B) /3DV 40 0 R /3DNode 20 0 R >>",
        ),
    ]
}
