// SPDX-License-Identifier: Apache-2.0
//! Clean-room synthetic tests for BRL-CAD v5 gzip sections (`BRL-04`),
//! v4 solid/combination/polysolid decoding (`BRL-04`), and extended v5
//! analytic quadric/swept primitives (`ID_RPC`, `ID_RHC`, `ID_EPA`, `ID_EHY`,
//! `ID_ETO`, `ID_PIPE`).

use std::io::Cursor;

use cadmpeg_ir::codec::{Codec, DecodeOptions, DecodeResult};
use cadmpeg_ir::design::units::UnitSymbol;
use cadmpeg_ir::products::ProductDefinitionKind;
use cadmpeg_ir::scalar::{FinitePoint3, FiniteVector3};
use cadmpeg_ir::tessellation::{Meshed, TessellationMesh};
use cadmpeg_ir::topology::{BodyKind, Color};
use cadmpeg_ir::CadIr;

use crate::loss::BrlcadLossCode;
use crate::test_support::{
    encode_avs, v4_granule, v4_ident_granule, v5_compressed_record, v5_global_record,
    v5_header_object, v5_object_record,
};
use crate::v4::GRANULE_LEN;
use crate::v5::{DB5_CHUNK_BYTES, DB5_MAGIC1, DB5_MAGIC2};
use crate::BrlcadCodec;

fn decode_bytes(bytes: &[u8]) -> DecodeResult {
    BrlcadCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("decode")
}

fn assert_valid_neutral(ir: &CadIr) {
    let report = cadmpeg_check::validate::validate_neutral(ir).expect("validate_neutral");
    assert!(
        report.findings.is_empty(),
        "unexpected validation findings: {:?}",
        report.findings
    );
}

fn ieee_crc32(data: &[u8]) -> u32 {
    const POLY: u32 = 0xedb8_8320;
    let mut crc = u32::MAX;
    for &byte in data {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            if (crc & 1) != 0 {
                crc = (crc >> 1) ^ POLY;
            } else {
                crc >>= 1;
            }
        }
    }
    !crc
}

/// Encodes `payload` as a valid RFC 1952 gzip member using RFC 1951 stored
/// (uncompressed) DEFLATE blocks.
fn gzip_stored(payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    // Header: ID1, ID2, CM=8 (deflate), FLG=0, MTIME=0, XFL=0, OS=255.
    out.extend_from_slice(&[0x1f, 0x8b, 0x08, 0x00, 0, 0, 0, 0, 0, 0xff]);
    let chunks: Vec<&[u8]> = if payload.is_empty() {
        vec![&[]]
    } else {
        payload.chunks(65_535).collect()
    };
    for (idx, chunk) in chunks.iter().enumerate() {
        let is_final = idx + 1 == chunks.len();
        out.push(u8::from(is_final));
        let len = u16::try_from(chunk.len()).expect("chunk len u16");
        let nlen = !len;
        out.extend_from_slice(&len.to_le_bytes());
        out.extend_from_slice(&nlen.to_le_bytes());
        out.extend_from_slice(chunk);
    }
    let crc = ieee_crc32(payload);
    let isize_val = u32::try_from(payload.len() & 0xffff_ffff).expect("isize u32");
    out.extend_from_slice(&crc.to_le_bytes());
    out.extend_from_slice(&isize_val.to_le_bytes());
    out
}

fn push_vec3(out: &mut Vec<u8>, v: [f64; 3]) {
    for c in v {
        out.extend_from_slice(&c.to_be_bytes());
    }
}

fn arb8_body(verts: [[f64; 3]; 8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(192);
    let v0 = verts[0];
    push_vec3(&mut out, v0);
    for v in &verts[1..] {
        push_vec3(&mut out, [v[0] - v0[0], v[1] - v0[1], v[2] - v0[2]]);
    }
    out
}

fn width_code(len: usize) -> u8 {
    if u8::try_from(len).is_ok() {
        0
    } else if u16::try_from(len).is_ok() {
        1
    } else {
        2
    }
}

fn push_var_uint(out: &mut Vec<u8>, code: u8, val: usize) {
    match code {
        0 => out.push(u8::try_from(val).expect("u8")),
        1 => out.extend_from_slice(&u16::try_from(val).expect("u16").to_be_bytes()),
        _ => out.extend_from_slice(&u32::try_from(val).expect("u32").to_be_bytes()),
    }
}

fn v5_record_with_compression(
    major: u8,
    minor: u8,
    name: &str,
    attrs: &[u8],
    attr_comp: u8,
    body: &[u8],
    body_comp: u8,
) -> Vec<u8> {
    let mut name_buf = name.as_bytes().to_vec();
    name_buf.push(0);
    let name_wid = width_code(name_buf.len());
    let attr_wid = width_code(attrs.len());
    let body_wid = width_code(body.len());

    let mut interior = Vec::new();
    push_var_uint(&mut interior, name_wid, name_buf.len());
    interior.extend_from_slice(&name_buf);
    push_var_uint(&mut interior, attr_wid, attrs.len());
    interior.extend_from_slice(attrs);
    push_var_uint(&mut interior, body_wid, body.len());
    interior.extend_from_slice(body);

    let mut obj_wid = 0_u8;
    let total_bytes = loop {
        let len_bytes = 1_usize << usize::from(obj_wid);
        let raw_len = 6 + len_bytes + interior.len() + 1;
        let padded = raw_len.div_ceil(DB5_CHUNK_BYTES) * DB5_CHUNK_BYTES;
        let chunks = padded / DB5_CHUNK_BYTES;
        let needed = width_code(chunks);
        if needed <= obj_wid {
            break padded;
        }
        obj_wid = needed;
    };
    let chunks = total_bytes / DB5_CHUNK_BYTES;
    let hflags = (obj_wid << 6) | 0x20 | (name_wid << 3);
    let aflags = (attr_wid << 6) | 0x20 | (attr_comp & 0x07);
    let bflags = (body_wid << 6) | 0x20 | (body_comp & 0x07);

    let mut out = Vec::with_capacity(total_bytes);
    out.push(DB5_MAGIC1);
    out.push(hflags);
    out.push(aflags);
    out.push(bflags);
    out.push(major);
    out.push(minor);
    push_var_uint(&mut out, obj_wid, chunks);
    out.extend_from_slice(&interior);
    while out.len() + 1 < total_bytes {
        out.push(0);
    }
    out.push(DB5_MAGIC2);
    out
}

fn v5_scene(records: &[Vec<u8>]) -> Vec<u8> {
    let mut bytes = Vec::new();
    bytes.extend_from_slice(&v5_header_object());
    bytes.extend_from_slice(&v5_global_record(&[
        ("title", "Wave 2 Verification"),
        ("units", "1.0"),
    ]));
    for rec in records {
        bytes.extend_from_slice(rec);
    }
    bytes
}

/// Checks that every undirected edge in a triangle mesh is shared by exactly
/// two half-edges with opposite orientations (closed 2-manifold watertightness).
fn assert_watertight_shaded(mesh: &TessellationMesh<FinitePoint3, FiniteVector3>, label: &str) {
    let TessellationMesh::CornerShadedList {
        vertices,
        triangles,
    } = mesh
    else {
        panic!("{label}: expected CornerShadedList");
    };
    assert!(!vertices.is_empty(), "{label}: empty vertices");
    assert!(!triangles.is_empty(), "{label}: empty triangles");

    let mut directed: std::collections::BTreeMap<(u32, u32), usize> =
        std::collections::BTreeMap::new();
    for tri in triangles {
        let [a, b, c] = tri.corners;
        for edge in [(a, b), (b, c), (c, a)] {
            *directed.entry(edge).or_insert(0) += 1;
        }
        let pa = vertices[usize::try_from(a).expect("a")].get();
        let pb = vertices[usize::try_from(b).expect("b")].get();
        let pc = vertices[usize::try_from(c).expect("c")].get();
        let e1 = [pb.x - pa.x, pb.y - pa.y, pb.z - pa.z];
        let e2 = [pc.x - pa.x, pc.y - pa.y, pc.z - pa.z];
        let cx = e1[1] * e2[2] - e1[2] * e2[1];
        let cy = e1[2] * e2[0] - e1[0] * e2[2];
        let cz = e1[0] * e2[1] - e1[1] * e2[0];
        let area2 = (cx * cx + cy * cy + cz * cz).sqrt();
        assert!(
            area2 > 1.0e-6,
            "{label}: degenerate triangle ({a}, {b}, {c}) area2={area2}"
        );
        for n in tri.normals {
            let nv = n.get();
            let len = (nv.x * nv.x + nv.y * nv.y + nv.z * nv.z).sqrt();
            assert!((len - 1.0).abs() < 1.0e-5, "{label}: non-unit normal {len}");
        }
    }
    for (&(u, v), &count) in &directed {
        assert_eq!(count, 1, "{label}: duplicate directed edge ({u}, {v})");
        assert_eq!(
            directed.get(&(v, u)).copied(),
            Some(1),
            "{label}: missing opposite half-edge for ({u}, {v})"
        );
    }
}

#[test]
fn v5_gzip_attributes_and_body_decode_cleanly_while_bzip2_and_corrupt_fail_honestly() {
    let box_verts = [
        [0.0, 0.0, 0.0],
        [10.0, 0.0, 0.0],
        [10.0, 10.0, 0.0],
        [0.0, 10.0, 0.0],
        [0.0, 0.0, 10.0],
        [10.0, 0.0, 10.0],
        [10.0, 10.0, 10.0],
        [0.0, 10.0, 10.0],
    ];
    let attrs_gz = gzip_stored(&encode_avs(&[("region", "R"), ("rgb", "40/180/90")]));
    let body_gz = gzip_stored(&arb8_body(box_verts));
    let db = v5_scene(&[v5_record_with_compression(
        1, 4, "gz_box.s", &attrs_gz, 1, &body_gz, 1,
    )]);

    let decoded = decode_bytes(&db);
    let ir = decoded.ir();
    assert_valid_neutral(ir);
    assert!(
        decoded.report().losses.is_empty(),
        "unexpected losses: {:?}",
        decoded.report().losses
    );
    assert_eq!(ir.geometry.bodies.len(), 1);
    assert_eq!(ir.geometry.bodies[0].kind, BodyKind::Solid);
    assert_eq!(
        ir.geometry.bodies[0].color,
        Some(Color::from_rgba8(40, 180, 90, 255))
    );

    // Corrupt gzip CRC32 emits ContainerMalformed.
    let mut bad_gz = body_gz.clone();
    let crc_idx = bad_gz.len() - 8;
    bad_gz[crc_idx] ^= 0xff;
    let corrupt_db = v5_scene(&[v5_compressed_record(1, 4, "bad_gz.s", &bad_gz, 1)]);
    let corrupt_res = decode_bytes(&corrupt_db);
    assert_valid_neutral(corrupt_res.ir());
    assert!(corrupt_res
        .report()
        .losses
        .iter()
        .any(|n| BrlcadLossCode::ContainerMalformed.matches(n)));

    // Bzip2 (ZZZ == 2) keeps firing CompressionUnsupported honestly.
    let bz_db = v5_scene(&[v5_compressed_record(1, 4, "bz_box.s", b"BZh9dummy", 2)]);
    let bz_res = decode_bytes(&bz_db);
    assert_valid_neutral(bz_res.ir());
    assert!(bz_res
        .report()
        .losses
        .iter()
        .any(|n| BrlcadLossCode::CompressionUnsupported.matches(n)));

    // Truncated gzip with 0-byte deflate stream emits ContainerMalformed.
    let mut empty_deflate_gz = vec![0x1f, 0x8b, 0x08, 0x00, 0, 0, 0, 0, 0, 0xff];
    empty_deflate_gz.extend_from_slice(&0_u32.to_le_bytes()); // CRC32
    empty_deflate_gz.extend_from_slice(&0_u32.to_le_bytes()); // ISIZE
    let trunc_gz_db = v5_scene(&[v5_compressed_record(
        1,
        4,
        "trunc_gz.s",
        &empty_deflate_gz,
        1,
    )]);
    let trunc_gz_res = decode_bytes(&trunc_gz_db);
    assert_valid_neutral(trunc_gz_res.ir());
    assert!(trunc_gz_res
        .report()
        .losses
        .iter()
        .any(|n| BrlcadLossCode::ContainerMalformed.matches(n)));

    // Gzip header with FEXTRA, FNAME, FCOMMENT, and FHCRC decodes cleanly.
    let raw_body = arb8_body(box_verts);
    let mut fancy_hdr = vec![0x1f, 0x8b, 0x08, 0x1e, 0, 0, 0, 0, 0, 0xff];
    fancy_hdr.extend_from_slice(&2_u16.to_le_bytes()); // XLEN = 2
    fancy_hdr.extend_from_slice(&[0xaa, 0xbb]); // FEXTRA
    fancy_hdr.extend_from_slice(b"box.s\0"); // FNAME
    fancy_hdr.extend_from_slice(b"comment\0"); // FCOMMENT
    let hcrc = u16::try_from(ieee_crc32(&fancy_hdr) & 0xffff).expect("hcrc");
    fancy_hdr.extend_from_slice(&hcrc.to_le_bytes());
    let plain_gz = gzip_stored(&raw_body);
    fancy_hdr.extend_from_slice(&plain_gz[10..]);
    let fancy_db = v5_scene(&[v5_compressed_record(1, 4, "fancy_gz.s", &fancy_hdr, 1)]);
    let fancy_res = decode_bytes(&fancy_db);
    assert_valid_neutral(fancy_res.ir());
    assert!(
        fancy_res.report().losses.is_empty(),
        "unexpected losses: {:?}",
        fancy_res.report().losses
    );
    assert_eq!(fancy_res.ir().geometry.bodies.len(), 1);
}

fn v4_solid_granule(s_type: u8, s_cgtype: i16, name: &str, values: &[f32]) -> [u8; GRANULE_LEN] {
    let mut g = [0_u8; GRANULE_LEN];
    g[0] = b'S';
    g[1] = s_type;
    let nb = name.as_bytes();
    let len = nb.len().min(15);
    g[2..2 + len].copy_from_slice(&nb[..len]);
    g[18..20].copy_from_slice(&s_cgtype.to_be_bytes());
    for (i, &val) in values.iter().take(24).enumerate() {
        let off = 20 + i * 4;
        g[off..off + 4].copy_from_slice(&val.to_be_bytes());
    }
    g
}

fn v4_comb_granule(
    name: &str,
    is_region: bool,
    region_id: i16,
    rgb: Option<[u8; 3]>,
    member_count: i16,
) -> [u8; GRANULE_LEN] {
    let mut g = [0_u8; GRANULE_LEN];
    g[0] = b'C';
    g[1] = if is_region { b'R' } else { b' ' };
    let nb = name.as_bytes();
    let len = nb.len().min(15);
    g[2..2 + len].copy_from_slice(&nb[..len]);
    g[18..20].copy_from_slice(&region_id.to_be_bytes());
    g[22..24].copy_from_slice(&member_count.to_be_bytes());
    if let Some([r, gr, b]) = rgb {
        g[30] = 1;
        g[31] = r;
        g[32] = gr;
        g[33] = b;
    }
    g
}

fn v4_memb_granule(relation: u8, inst_name: &str, mat: [f32; 16]) -> [u8; GRANULE_LEN] {
    let mut g = [0_u8; GRANULE_LEN];
    g[0] = b'M';
    g[1] = relation;
    let nb = inst_name.as_bytes();
    let len = nb.len().min(15);
    g[18..18 + len].copy_from_slice(&nb[..len]);
    for (i, &v) in mat.iter().enumerate() {
        let off = 36 + i * 4;
        g[off..off + 4].copy_from_slice(&v.to_be_bytes());
    }
    g
}

fn v4_poly_head(name: &str) -> [u8; GRANULE_LEN] {
    let mut g = [0_u8; GRANULE_LEN];
    g[0] = b'P';
    let nb = name.as_bytes();
    let len = nb.len().min(15);
    g[2..2 + len].copy_from_slice(&nb[..len]);
    g
}

fn v4_poly_data(verts: &[[f32; 3]]) -> [u8; GRANULE_LEN] {
    let mut g = [0_u8; GRANULE_LEN];
    g[0] = b'Q';
    g[1] = u8::try_from(verts.len()).expect("poly vert count");
    for (i, &[x, y, z]) in verts.iter().take(5).enumerate() {
        let off = 4 + i * 12;
        g[off..off + 4].copy_from_slice(&x.to_be_bytes());
        g[off + 4..off + 8].copy_from_slice(&y.to_be_bytes());
        g[off + 8..off + 12].copy_from_slice(&z.to_be_bytes());
    }
    g
}

#[test]
fn v4_solids_union_combination_and_polysolid_decode_with_zero_losses() {
    let mut db = Vec::new();
    db.extend_from_slice(&v4_ident_granule(1, "V4 Clean-Room Assembly"));

    // ARB8 box (10x10x10).
    let box_vals = [
        0.0_f32, 0.0, 0.0, // v0
        10.0, 0.0, 0.0, // d1
        10.0, 10.0, 0.0, // d2
        0.0, 10.0, 0.0, // d3
        0.0, 0.0, 10.0, // d4
        10.0, 0.0, 10.0, // d5
        10.0, 10.0, 10.0, // d6
        0.0, 10.0, 10.0, // d7
    ];
    db.extend_from_slice(&v4_solid_granule(4, 8, "box.s", &box_vals));

    // SPH sphere radius 5.
    let sph_vals = [
        0.0_f32, 0.0, 0.0, // V
        5.0, 0.0, 0.0, // A
        0.0, 5.0, 0.0, // B
        0.0, 0.0, 5.0, // C
    ];
    db.extend_from_slice(&v4_solid_granule(3, 11, "ball.s", &sph_vals));

    // REC cylinder height 12, radius 3.
    let rec_vals = [
        0.0_f32, 0.0, 0.0, // V
        0.0, 0.0, 12.0, // H
        3.0, 0.0, 0.0, // A
        0.0, 3.0, 0.0, // B
        3.0, 0.0, 0.0, // C
        0.0, 3.0, 0.0, // D
    ];
    db.extend_from_slice(&v4_solid_granule(2, 13, "cyl.s", &rec_vals));

    // TOR torus major 15, minor 3.
    let tor_vals = [
        0.0_f32, 0.0, 0.0, // V
        0.0, 0.0, 3.0, // H (|H| = r_h)
        15.0, 0.0, 0.0, // A (|A| = r_a)
        0.0, 15.0, 0.0, // B
    ];
    db.extend_from_slice(&v4_solid_granule(1, 17, "tor.s", &tor_vals));

    // Pure-union region combination with transform and RGB color.
    let tf: [f32; 16] = [
        1.0, 0.0, 0.0, 20.0, //
        0.0, 1.0, 0.0, 30.0, //
        0.0, 0.0, 1.0, 40.0, //
        0.0, 0.0, 0.0, 1.0,
    ];
    let id: [f32; 16] = [
        1.0, 0.0, 0.0, 0.0, //
        0.0, 1.0, 0.0, 0.0, //
        0.0, 0.0, 1.0, 0.0, //
        0.0, 0.0, 0.0, 1.0,
    ];
    db.extend_from_slice(&v4_comb_granule(
        "asm.r",
        true,
        1001,
        Some([220, 80, 30]),
        4,
    ));
    db.extend_from_slice(&v4_memb_granule(b'u', "box.s", tf));
    db.extend_from_slice(&v4_memb_granule(b'u', "ball.s", id));
    db.extend_from_slice(&v4_memb_granule(b'u', "cyl.s", id));
    db.extend_from_slice(&v4_memb_granule(b'u', "tor.s", id));

    // Polysolid tetrahedron (4 triangles).
    db.extend_from_slice(&v4_poly_head("tetra.pg"));
    db.extend_from_slice(&v4_poly_data(&[
        [0.0, 0.0, 0.0],
        [0.0, 10.0, 0.0],
        [10.0, 0.0, 0.0],
    ]));
    db.extend_from_slice(&v4_poly_data(&[
        [0.0, 0.0, 0.0],
        [10.0, 0.0, 0.0],
        [0.0, 0.0, 10.0],
    ]));
    db.extend_from_slice(&v4_poly_data(&[
        [10.0, 0.0, 0.0],
        [0.0, 10.0, 0.0],
        [0.0, 0.0, 10.0],
    ]));
    db.extend_from_slice(&v4_poly_data(&[
        [0.0, 10.0, 0.0],
        [0.0, 0.0, 0.0],
        [0.0, 0.0, 10.0],
    ]));

    let decoded = decode_bytes(&db);
    let ir = decoded.ir();
    assert_valid_neutral(ir);
    assert!(
        decoded.report().losses.is_empty(),
        "unexpected losses: {:?}",
        decoded.report().losses
    );
    assert_eq!(
        ir.model.product_definitions[0]
            .units
            .as_ref()
            .map(|u| u.length),
        Some(UnitSymbol::Mm)
    );
    assert_eq!(ir.geometry.bodies.len(), 4);
    assert!(ir.geometry.bodies.iter().all(|b| b.kind == BodyKind::Solid));
    assert_eq!(
        ir.geometry.bodies[0].color,
        Some(Color::from_rgba8(220, 80, 30, 255))
    );
    assert_eq!(ir.model.tessellations.len(), 1);
    let asm = ir
        .model
        .product_definitions
        .iter()
        .find(|d| d.source_name.as_deref() == Some("asm.r"))
        .expect("asm.r");
    assert_eq!(asm.kind, Some(ProductDefinitionKind::Part));
    assert_eq!(asm.occurrences.len(), 4);
    let occ_box = ir
        .model
        .occurrences
        .iter()
        .find(|o| asm.occurrences.contains(&o.id) && o.name.as_deref() == Some("box.s"))
        .expect("box.s occ");
    let rows = occ_box.transform.expect("transform").affine_rows();
    assert!((rows[0][3] - 20.0).abs() < 1.0e-5);
    assert!((rows[1][3] - 30.0).abs() < 1.0e-5);
    assert!((rows[2][3] - 40.0).abs() < 1.0e-5);
}

#[test]
fn v4_non_union_combination_and_unsupported_granule_report_losses_honestly() {
    let mut db = Vec::new();
    db.extend_from_slice(&v4_ident_granule(1, "V4 Guards"));
    let id: [f32; 16] = [
        1.0, 0.0, 0.0, 0.0, //
        0.0, 1.0, 0.0, 0.0, //
        0.0, 0.0, 1.0, 0.0, //
        0.0, 0.0, 0.0, 1.0,
    ];
    db.extend_from_slice(&v4_comb_granule("cut.r", true, 50, None, 2));
    db.extend_from_slice(&v4_memb_granule(b'u', "a.s", id));
    db.extend_from_slice(&v4_memb_granule(b'-', "b.s", id));
    db.extend_from_slice(&v4_granule(b'A')); // ID_ARS_A unsupported

    let decoded = decode_bytes(&db);
    let ir = decoded.ir();
    assert_valid_neutral(ir);
    let cut = ir
        .model
        .product_definitions
        .iter()
        .find(|d| d.source_name.as_deref() == Some("cut.r"))
        .expect("cut.r");
    assert!(cut.occurrences.is_empty());
    let losses = &decoded.report().losses;
    assert!(losses
        .iter()
        .any(|n| BrlcadLossCode::CsgBooleanUnlowered.matches(n)));
    assert!(losses
        .iter()
        .any(|n| BrlcadLossCode::V4BodyPending.matches(n)));
}

#[test]
fn extended_v5_quadric_and_pipe_primitives_lower_to_watertight_meshes() {
    // ID_RPC (minor 17 in V5BrlcadMinor)
    let mut rpc = Vec::new();
    push_vec3(&mut rpc, [0.0, 0.0, 0.0]);
    push_vec3(&mut rpc, [0.0, 0.0, 12.0]);
    push_vec3(&mut rpc, [8.0, 0.0, 0.0]);
    rpc.extend_from_slice(&5.0_f64.to_be_bytes());

    // ID_RHC (minor 18 in V5BrlcadMinor)
    let mut rhc = Vec::new();
    push_vec3(&mut rhc, [0.0, 0.0, 0.0]);
    push_vec3(&mut rhc, [0.0, 0.0, 12.0]);
    push_vec3(&mut rhc, [8.0, 0.0, 0.0]);
    rhc.extend_from_slice(&5.0_f64.to_be_bytes());
    rhc.extend_from_slice(&2.5_f64.to_be_bytes());

    // ID_EPA (minor 19 in V5BrlcadMinor)
    let mut epa = Vec::new();
    push_vec3(&mut epa, [0.0, 0.0, 0.0]);
    push_vec3(&mut epa, [0.0, 0.0, 10.0]);
    push_vec3(&mut epa, [1.0, 0.0, 0.0]);
    epa.extend_from_slice(&6.0_f64.to_be_bytes());
    epa.extend_from_slice(&4.0_f64.to_be_bytes());

    // ID_EHY (minor 20 in V5BrlcadMinor)
    let mut ehy = Vec::new();
    push_vec3(&mut ehy, [0.0, 0.0, 0.0]);
    push_vec3(&mut ehy, [0.0, 0.0, 10.0]);
    push_vec3(&mut ehy, [1.0, 0.0, 0.0]);
    ehy.extend_from_slice(&6.0_f64.to_be_bytes());
    ehy.extend_from_slice(&4.0_f64.to_be_bytes());
    ehy.extend_from_slice(&3.0_f64.to_be_bytes());

    // ID_ETO (minor 21 in V5BrlcadMinor)
    let mut eto = Vec::new();
    push_vec3(&mut eto, [0.0, 0.0, 0.0]);
    push_vec3(&mut eto, [0.0, 0.0, 1.0]);
    push_vec3(&mut eto, [4.0, 0.0, 0.0]);
    eto.extend_from_slice(&15.0_f64.to_be_bytes());
    eto.extend_from_slice(&2.0_f64.to_be_bytes());

    // Solid bent ID_PIPE (minor 15)
    let mut pipe_solid = Vec::new();
    pipe_solid.extend_from_slice(&3_u32.to_be_bytes());
    for (pt, id, od, bend) in [
        ([0.0, 0.0, 0.0], 0.0_f64, 4.0_f64, 0.0_f64),
        ([0.0, 0.0, 20.0], 0.0, 4.0, 6.0),
        ([20.0, 0.0, 20.0], 0.0, 4.0, 0.0),
    ] {
        push_vec3(&mut pipe_solid, pt);
        pipe_solid.extend_from_slice(&id.to_be_bytes());
        pipe_solid.extend_from_slice(&od.to_be_bytes());
        pipe_solid.extend_from_slice(&bend.to_be_bytes());
    }

    // Hollow straight ID_PIPE (minor 15)
    let mut pipe_hollow = Vec::new();
    pipe_hollow.extend_from_slice(&2_u32.to_be_bytes());
    for (pt, id, od, bend) in [
        ([0.0, 0.0, 0.0], 4.0_f64, 8.0_f64, 0.0_f64),
        ([0.0, 0.0, 25.0], 4.0, 8.0, 0.0),
    ] {
        push_vec3(&mut pipe_hollow, pt);
        pipe_hollow.extend_from_slice(&id.to_be_bytes());
        pipe_hollow.extend_from_slice(&od.to_be_bytes());
        pipe_hollow.extend_from_slice(&bend.to_be_bytes());
    }

    let db = v5_scene(&[
        v5_object_record(0, 1, 17, Some("arch.rpc"), None, Some(&rpc)),
        v5_object_record(0, 1, 18, Some("hyp.rhc"), None, Some(&rhc)),
        v5_object_record(0, 1, 19, Some("dome.epa"), None, Some(&epa)),
        v5_object_record(0, 1, 20, Some("nose.ehy"), None, Some(&ehy)),
        v5_object_record(0, 1, 21, Some("oval.eto"), None, Some(&eto)),
        v5_object_record(0, 1, 15, Some("rod.pipe"), None, Some(&pipe_solid)),
        v5_object_record(0, 1, 15, Some("tube.pipe"), None, Some(&pipe_hollow)),
    ]);

    let decoded = decode_bytes(&db);
    let ir = decoded.ir();
    assert_valid_neutral(ir);
    assert!(
        decoded.report().losses.is_empty(),
        "unexpected losses: {:?}",
        decoded.report().losses
    );
    assert_eq!(ir.model.tessellations.len(), 7);
    for tess in &ir.model.tessellations {
        let label = match &tess.of {
            Meshed::Definition { name: Some(n), .. } => n.as_str(),
            _ => "unnamed",
        };
        assert_watertight_shaded(tess.mesh(), label);
    }

    // Unsupported ID_HALF keeps firing CsgPrimitivePending honestly.
    let half_db = v5_scene(&[v5_object_record(
        0,
        1,
        6,
        Some("cut.half"),
        None,
        Some(&[0_u8; 32]),
    )]);
    let half_res = decode_bytes(&half_db);
    assert_valid_neutral(half_res.ir());
    assert!(half_res
        .report()
        .losses
        .iter()
        .any(|n| BrlcadLossCode::CsgPrimitivePending.matches(n)));
}
