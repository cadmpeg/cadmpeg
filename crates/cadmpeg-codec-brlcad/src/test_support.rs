// SPDX-License-Identifier: Apache-2.0
//! Clean-room synthetic BRL-CAD v5 and v4 binary database builders for tests.

use crate::v4::{GRANULE_LEN, ID_IDENT};
use crate::v5::{
    BOT_FLAG_HAS_SURFACE_NORMALS, BOT_FLAG_USE_FLOATS, BOT_MODE_PLATE, BOT_MODE_SOLID,
    BOT_ORIENT_CCW, BOT_ORIENT_CW, COMB_TOKEN_LEAF, COMB_TOKEN_SUBTRACT, COMB_TOKEN_UNION,
    DB5_CHUNK_BYTES, DB5_MAGIC1, DB5_MAGIC2,
};

/// Minimal valid 8-byte BRL-CAD v5 database header object (`v......5`).
pub(crate) fn v5_header_object() -> Vec<u8> {
    vec![
        DB5_MAGIC1, 0x01, // HFlags: Object_Wid=0 (8-bit), N=0, DLI=1 (HeaderObject)
        0x00, // AFlags
        0x00, // BFlags
        0x00, // Major_Type = RESERVED
        0x00, // Minor_Type = 0
        0x01, // Object_Length = 1 chunk (8 bytes)
        DB5_MAGIC2,
    ]
}

fn width_code_for(len: usize) -> u8 {
    if u8::try_from(len).is_ok() {
        0
    } else if u16::try_from(len).is_ok() {
        1
    } else {
        2
    }
}

fn push_var_uint(out: &mut Vec<u8>, width_code: u8, value: usize) {
    match width_code {
        0 => out.push(u8::try_from(value).expect("u8 fit")),
        1 => out.extend_from_slice(&u16::try_from(value).expect("u16 fit").to_be_bytes()),
        2 => out.extend_from_slice(&u32::try_from(value).expect("u32 fit").to_be_bytes()),
        _ => out.extend_from_slice(&u64::try_from(value).expect("u64 fit").to_be_bytes()),
    }
}

/// Encodes an uncompressed AVS key-value block (`k1\0v1\0...\0`).
pub(crate) fn encode_avs(pairs: &[(&str, &str)]) -> Vec<u8> {
    let mut out = Vec::new();
    for (k, v) in pairs {
        out.extend_from_slice(k.as_bytes());
        out.push(0);
        out.extend_from_slice(v.as_bytes());
        out.push(0);
    }
    out.push(0);
    out
}

/// Builds an uncompressed BRL-CAD v5 external object record (8-byte aligned,
/// framed by `DB5_MAGIC1` and `DB5_MAGIC2`).
pub(crate) fn v5_object_record(
    dli: u8,
    major_type: u8,
    minor_type: u8,
    name: Option<&str>,
    attrs: Option<&[u8]>,
    body: Option<&[u8]>,
) -> Vec<u8> {
    build_v5_record(dli, major_type, minor_type, name, attrs, body, (0, 0))
}

/// Builds a BRL-CAD v5 external object record with explicit `(attr, body)`
/// compression flags.
pub(crate) fn v5_compressed_record(
    major_type: u8,
    minor_type: u8,
    name: &str,
    body: &[u8],
    body_compression: u8,
) -> Vec<u8> {
    build_v5_record(
        0,
        major_type,
        minor_type,
        Some(name),
        None,
        Some(body),
        (0, body_compression),
    )
}

fn build_v5_record(
    dli: u8,
    major_type: u8,
    minor_type: u8,
    name: Option<&str>,
    attrs: Option<&[u8]>,
    body: Option<&[u8]>,
    compression: (u8, u8),
) -> Vec<u8> {
    let (attr_compression, body_compression) = compression;
    let mut name_buf = Vec::new();
    let (name_present, name_wid) = match name {
        Some(n) => {
            name_buf.extend_from_slice(n.as_bytes());
            name_buf.push(0);
            (true, width_code_for(name_buf.len()))
        }
        None => (false, 0),
    };

    let (attr_present, attr_wid, attr_slice) = match attrs {
        Some(a) => (true, width_code_for(a.len()), a),
        None => (false, 0, &[][..]),
    };

    let (body_present, body_wid, body_slice) = match body {
        Some(b) => (true, width_code_for(b.len()), b),
        None => (false, 0, &[][..]),
    };

    let mut interior = Vec::new();
    if name_present {
        push_var_uint(&mut interior, name_wid, name_buf.len());
        interior.extend_from_slice(&name_buf);
    }
    if attr_present {
        push_var_uint(&mut interior, attr_wid, attr_slice.len());
        interior.extend_from_slice(attr_slice);
    }
    if body_present {
        push_var_uint(&mut interior, body_wid, body_slice.len());
        interior.extend_from_slice(body_slice);
    }

    // Choose Object_Length width so `6 + obj_len_width + interior.len() + 1`
    // rounds up cleanly to a multiple of 8 bytes.
    let mut obj_wid = 0_u8;
    let total_bytes = loop {
        let len_field_bytes = 1_usize << usize::from(obj_wid);
        let raw_len = 6 + len_field_bytes + interior.len() + 1;
        let padded = raw_len.div_ceil(DB5_CHUNK_BYTES) * DB5_CHUNK_BYTES;
        let chunks = padded / DB5_CHUNK_BYTES;
        let needed_wid = width_code_for(chunks);
        if needed_wid <= obj_wid {
            break padded;
        }
        obj_wid = needed_wid;
    };

    let chunks = total_bytes / DB5_CHUNK_BYTES;
    let hflags =
        (obj_wid << 6) | (if name_present { 0x20 } else { 0 }) | (name_wid << 3) | (dli & 0x03);
    let aflags =
        (attr_wid << 6) | (if attr_present { 0x20 } else { 0 }) | (attr_compression & 0x07);
    let bflags =
        (body_wid << 6) | (if body_present { 0x20 } else { 0 }) | (body_compression & 0x07);

    let mut out = Vec::with_capacity(total_bytes);
    out.push(DB5_MAGIC1);
    out.push(hflags);
    out.push(aflags);
    out.push(bflags);
    out.push(major_type);
    out.push(minor_type);
    push_var_uint(&mut out, obj_wid, chunks);
    out.extend_from_slice(&interior);
    while out.len() + 1 < total_bytes {
        out.push(0);
    }
    out.push(DB5_MAGIC2);
    assert_eq!(out.len(), total_bytes);
    out
}

/// Builds a BRL-CAD v5 `_GLOBAL` attribute-only record.
pub(crate) fn v5_global_record(attrs: &[(&str, &str)]) -> Vec<u8> {
    let avs = encode_avs(attrs);
    v5_object_record(0, 2, 0, Some("_GLOBAL"), Some(&avs), None)
}

/// Builds a BRL-CAD v5 `ID_BOT` body in double precision (`f64`, CCW, solid).
pub(crate) fn v5_bot_body_f64(vertices: &[[f64; 3]], faces: &[[u32; 3]]) -> Vec<u8> {
    let mut body = Vec::new();
    body.extend_from_slice(&u32::try_from(vertices.len()).expect("vlen").to_be_bytes());
    body.extend_from_slice(&u32::try_from(faces.len()).expect("flen").to_be_bytes());
    body.push(BOT_ORIENT_CCW);
    body.push(BOT_MODE_SOLID);
    body.extend_from_slice(&0_u16.to_be_bytes());
    for &[x, y, z] in vertices {
        body.extend_from_slice(&x.to_be_bytes());
        body.extend_from_slice(&y.to_be_bytes());
        body.extend_from_slice(&z.to_be_bytes());
    }
    for &[a, b, c] in faces {
        body.extend_from_slice(&a.to_be_bytes());
        body.extend_from_slice(&b.to_be_bytes());
        body.extend_from_slice(&c.to_be_bytes());
    }
    body
}

/// Builds a BRL-CAD v5 `ID_BOT` body in single precision (`f32`, CW, plate mode
/// with face thicknesses and corner normals).
pub(crate) fn v5_bot_body_f32_plate_cw_shaded(
    vertices: &[[f32; 3]],
    faces: &[[u32; 3]],
    normals: &[[f32; 3]],
    face_normals: &[[u32; 3]],
) -> Vec<u8> {
    let flags = BOT_FLAG_USE_FLOATS | BOT_FLAG_HAS_SURFACE_NORMALS;
    let mut body = Vec::new();
    body.extend_from_slice(&u32::try_from(vertices.len()).expect("vlen").to_be_bytes());
    body.extend_from_slice(&u32::try_from(faces.len()).expect("flen").to_be_bytes());
    body.push(BOT_ORIENT_CW);
    body.push(BOT_MODE_PLATE);
    body.extend_from_slice(&flags.to_be_bytes());
    for &[x, y, z] in vertices {
        body.extend_from_slice(&x.to_be_bytes());
        body.extend_from_slice(&y.to_be_bytes());
        body.extend_from_slice(&z.to_be_bytes());
    }
    for &[a, b, c] in faces {
        body.extend_from_slice(&a.to_be_bytes());
        body.extend_from_slice(&b.to_be_bytes());
        body.extend_from_slice(&c.to_be_bytes());
    }
    // Plate thicknesses (f32 per face) + face_mode bitvector.
    for _ in faces {
        body.extend_from_slice(&2.5_f32.to_be_bytes());
    }
    let mode_bytes = faces.len().div_ceil(8);
    body.resize(body.len() + mode_bytes, 0);
    // Surface normals section.
    body.extend_from_slice(&u32::try_from(normals.len()).expect("nlen").to_be_bytes());
    body.extend_from_slice(
        &u32::try_from(face_normals.len())
            .expect("fnlen")
            .to_be_bytes(),
    );
    for &[nx, ny, nz] in normals {
        body.extend_from_slice(&nx.to_be_bytes());
        body.extend_from_slice(&ny.to_be_bytes());
        body.extend_from_slice(&nz.to_be_bytes());
    }
    for &[a, b, c] in face_normals {
        body.extend_from_slice(&a.to_be_bytes());
        body.extend_from_slice(&b.to_be_bytes());
        body.extend_from_slice(&c.to_be_bytes());
    }
    body
}

/// Builds a BRL-CAD v5 `ID_COMBINATION` body.
pub(crate) fn v5_comb_body(
    matrices: &[[f64; 16]],
    leaves: &[(&str, Option<usize>)],
    rpn: &[u8],
) -> Vec<u8> {
    let mut leaf_buf = Vec::new();
    let wid = 0_u8;
    for &(name, mat_idx) in leaves {
        leaf_buf.extend_from_slice(name.as_bytes());
        leaf_buf.push(0);
        if !matrices.is_empty() {
            let idx = match mat_idx {
                Some(i) => u8::try_from(i).expect("mat idx u8"),
                None => u8::MAX,
            };
            leaf_buf.push(idx);
        }
    }

    let mut body = Vec::new();
    body.push(wid);
    push_var_uint(&mut body, wid, matrices.len());
    push_var_uint(&mut body, wid, leaves.len());
    push_var_uint(&mut body, wid, leaf_buf.len());
    push_var_uint(&mut body, wid, rpn.len());
    for mat in matrices {
        for &val in mat {
            body.extend_from_slice(&val.to_be_bytes());
        }
    }
    body.extend_from_slice(&leaf_buf);
    body.extend_from_slice(rpn);
    body
}

/// Builds a rich synthetic BRL-CAD v5 `.g` fixture containing `_GLOBAL`,
/// two `ID_BOT` meshes, an `ID_ARB8`, an `ID_SPH`, an `ID_BREP`, a pure-union
/// `ID_COMBINATION` with matrix transform, a subtraction `ID_COMBINATION`, and
/// a free-storage record.
pub(crate) fn sample_v5_scene() -> Vec<u8> {
    let mut bytes = Vec::new();
    bytes.extend_from_slice(&v5_header_object());
    bytes.extend_from_slice(&v5_global_record(&[
        ("title", "Synthetic BRL-CAD v5 Assembly"),
        ("units", "25.4"),
        (
            "regionid_colortable",
            "{1 99 200 100 50} {100 199 50 150 250}",
        ),
        ("custom_note", "clean-room fixture"),
    ]));

    // Tetrahedron ID_BOT (f64, CCW, solid, colored orange).
    let bot_body = v5_bot_body_f64(
        &[
            [0.0, 0.0, 0.0],
            [10.0, 0.0, 0.0],
            [0.0, 10.0, 0.0],
            [0.0, 0.0, 10.0],
        ],
        &[[0, 2, 1], [0, 1, 3], [1, 2, 3], [2, 0, 3]],
    );
    let bot_attrs = encode_avs(&[
        ("region", "R"),
        ("region_id", "1001"),
        ("material_id", "1"),
        ("los", "100"),
        ("rgb", "255/128/0"),
        ("oshader", "plastic"),
    ]);
    bytes.extend_from_slice(&v5_object_record(
        0,
        1,
        30,
        Some("tetra.bot"),
        Some(&bot_attrs),
        Some(&bot_body),
    ));

    // Plate-mode CW single-triangle f32 ID_BOT with normals.
    let plate_body = v5_bot_body_f32_plate_cw_shaded(
        &[[0.0, 0.0, 0.0], [0.0, 5.0, 0.0], [5.0, 0.0, 0.0]],
        &[[0, 1, 2]],
        &[[0.0, 0.0, 1.0]],
        &[[0, 0, 0]],
    );
    bytes.extend_from_slice(&v5_object_record(
        0,
        1,
        30,
        Some("plate.bot"),
        None,
        Some(&plate_body),
    ));

    // Stub CSG primitives (ID_ARB8=4, ID_SPH=10) and ID_BREP=37.
    bytes.extend_from_slice(&v5_object_record(
        0,
        1,
        4,
        Some("box.s"),
        None,
        Some(&[0_u8; 24]),
    ));
    bytes.extend_from_slice(&v5_object_record(
        0,
        1,
        10,
        Some("ball.s"),
        None,
        Some(&[0_u8; 16]),
    ));
    bytes.extend_from_slice(&v5_object_record(
        0,
        1,
        37,
        Some("shell.brep"),
        None,
        Some(b"3D Geometry File Format 50"),
    ));

    // Pure-union assembly combination placing tetra.bot translated by (100, 200, 300)
    // and plate.bot at identity.
    let translate_mat: [f64; 16] = [
        1.0, 0.0, 0.0, 100.0, //
        0.0, 1.0, 0.0, 200.0, //
        0.0, 0.0, 1.0, 300.0, //
        0.0, 0.0, 0.0, 1.0,
    ];
    let asm_body = v5_comb_body(
        &[translate_mat],
        &[("tetra.bot", Some(0)), ("plate.bot", None)],
        &[COMB_TOKEN_LEAF, COMB_TOKEN_LEAF, COMB_TOKEN_UNION],
    );
    bytes.extend_from_slice(&v5_object_record(
        0,
        1,
        31,
        Some("mesh_asm.g"),
        None,
        Some(&asm_body),
    ));

    // Non-union CSG subtraction region (box.s - ball.s).
    let cut_body = v5_comb_body(
        &[],
        &[("box.s", None), ("ball.s", None)],
        &[COMB_TOKEN_LEAF, COMB_TOKEN_LEAF, COMB_TOKEN_SUBTRACT],
    );
    let cut_attrs = encode_avs(&[("region", "R"), ("region_id", "1002")]);
    bytes.extend_from_slice(&v5_object_record(
        0,
        1,
        31,
        Some("cut_part.r"),
        Some(&cut_attrs),
        Some(&cut_body),
    ));

    // Free storage record (DLI = 2).
    bytes.extend_from_slice(&v5_object_record(2, 0, 0, None, None, None));

    bytes
}

/// Builds a 128-byte BRL-CAD v4 `ID_IDENT` granule.
pub(crate) fn v4_ident_granule(unit_code: u8, title: &str) -> [u8; GRANULE_LEN] {
    let mut g = [0_u8; GRANULE_LEN];
    g[0] = ID_IDENT;
    g[1] = unit_code;
    g[2..4].copy_from_slice(b"v4");
    let title_bytes = title.as_bytes();
    let copy_len = title_bytes.len().min(71);
    g[8..8 + copy_len].copy_from_slice(&title_bytes[..copy_len]);
    g
}

/// Builds a 128-byte BRL-CAD v4 granule with the given record ID byte.
pub(crate) fn v4_granule(id: u8) -> [u8; GRANULE_LEN] {
    let mut g = [0_u8; GRANULE_LEN];
    g[0] = id;
    g
}

/// Builds a synthetic BRL-CAD v4 database with `ID_IDENT` + solid/comb/member/free
/// granules.
pub(crate) fn sample_v4_database() -> Vec<u8> {
    let mut bytes = Vec::new();
    bytes.extend_from_slice(&v4_ident_granule(4, "Legacy V4 Gearbox"));
    bytes.extend_from_slice(&v4_granule(b'S'));
    bytes.extend_from_slice(&v4_granule(b'C'));
    bytes.extend_from_slice(&v4_granule(b'M'));
    bytes.extend_from_slice(&v4_granule(b'F'));
    bytes
}
