// SPDX-License-Identifier: Apache-2.0
//! Clean-room synthetic tests for Wave 1 U3D decoding:
//! - ECMA-363 §9.10 adaptive arithmetic bitstream round-trip (static contexts,
//!   dynamic contexts, escape symbols, histogram halving at `0x1FFF`, and E3
//!   underflow renormalization)
//! - Compressed vs uncompressed `CLOD Base Mesh Continuation` (`0xFFFFFF3B`)
//!   producing bit-identical geometry and closed-box volume
//! - `CLOD Progressive Mesh Continuation` (`0xFFFFFF3C`) refining base meshes
//!   (plus honest loss when optional texture coordinate diffs are flagged)
//! - `Point Set` (`0xFFFFFF36`/`0xFFFFFF3E`) and `Line Set`
//!   (`0xFFFFFF37`/`0xFFFFFF3F`) in uncompressed and compressed modes
//! - Two-material U3D scene (`0xFFFFFF54` + `0xFFFFFF53` + `0xFFFFFF45`)
//!   binding distinct per-face `TessellationTriangleGroup` appearances (both
//!   standalone `.u3d` and embedded in 3D `.pdf`)
//! - Hostile, truncated, and over-limit arithmetic streams returning clean
//!   errors without panic or hang

use std::collections::BTreeMap;
use std::io::Cursor;

use cadmpeg_core::decode::WorkBudget;
use cadmpeg_ir::appearance::AppearanceTarget;
use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::topology::BodyKind;

use crate::bitstream::{
    BitStreamReader, DynamicContext, HALF, INTERVAL_MASK, MAX_AC_WORK, NOT_THREE_QUARTER, QUARTER,
    STATIC_FULL,
};
use crate::loss::U3dLossCode;
use crate::test_support::{
    build_3d_pdf_annotation, build_block, build_group_node, build_model_node, build_modifier_chain,
    build_u3d_file, identity_matrix_with_translation, push_f32, push_u32, push_u3d_string,
};
use crate::u3d::{U3dBlockKind, PROFILE_NO_COMPRESSION};
use crate::U3dCodec;

const CTX_SHADING_ID: u32 = 0x0001;
const CTX_BASE_POS_IDX: u32 = 0x0002;
const CTX_BASE_NORM_IDX: u32 = 0x0003;
const CTX_PROG_SPLIT_IDX: u32 = 0x0010;
const CTX_PROG_SIGN: u32 = 0x0011;
const CTX_PROG_POS_DIFF: u32 = 0x0012;
const CTX_PROG_NORM_COUNT: u32 = 0x0013;
const CTX_PROG_NORM_DIFF: u32 = 0x0014;
const CTX_PROG_NEW_FACE_COUNT: u32 = 0x0015;
const CTX_PROG_UPD_FACE_COUNT: u32 = 0x0016;
const CTX_PROG_FACE_IDX: u32 = 0x0017;
const CTX_PROG_CORNER_SLOT: u32 = 0x0018;
const CTX_PROG_TEX_FLAG: u32 = 0x0019;
const CTX_POINT_SIGN: u32 = 0x0020;
const CTX_POINT_POS_DIFF: u32 = 0x0021;
const CTX_POINT_NORM_DIFF: u32 = 0x0022;
const CTX_POINT_SHADING_ID: u32 = 0x0023;
const CTX_LINE_SIGN: u32 = 0x0030;
const CTX_LINE_POS_DIFF: u32 = 0x0031;
const CTX_LINE_SEG_START: u32 = 0x0032;
const CTX_LINE_SEG_END: u32 = 0x0033;
const CTX_LINE_SHADING_ID: u32 = 0x0034;

/// Clean-room test-only ECMA-363 §9.10 adaptive arithmetic bitstream encoder
/// writing bit-reversed 32-bit little-endian words (matching `BitStreamReader`).
struct TestBitStreamWriter {
    words: Vec<u8>,
    bit_buf: u32,
    bits_filled: u8,
    high: u32,
    low: u32,
    underflow: u32,
    compressed: bool,
    contexts: BTreeMap<u32, DynamicContext>,
}

impl TestBitStreamWriter {
    fn new(compressed: bool) -> Self {
        Self {
            words: Vec::new(),
            bit_buf: 0,
            bits_filled: 0,
            high: INTERVAL_MASK,
            low: 0,
            underflow: 0,
            compressed,
            contexts: BTreeMap::new(),
        }
    }

    fn emit_bit(&mut self, bit: u32) {
        self.bit_buf = (self.bit_buf << 1) | (bit & 1);
        self.bits_filled += 1;
        if self.bits_filled == 32 {
            // Reverse bits so bit 0 written ends up in bit 0 of the LE word,
            // matching `u32::from_le_bytes(word).reverse_bits()` on decode.
            let stored = self.bit_buf.reverse_bits();
            self.words.extend_from_slice(&stored.to_le_bytes());
            self.bit_buf = 0;
            self.bits_filled = 0;
        }
    }

    fn emit_bit_with_underflow(&mut self, bit: u32) {
        self.emit_bit(bit);
        let opp = bit ^ 1;
        for _ in 0..self.underflow {
            self.emit_bit(opp);
        }
        self.underflow = 0;
    }

    fn write_raw_bits(&mut self, value: u32, bit_count: u8) {
        for shift in (0..bit_count).rev() {
            self.emit_bit((value >> shift) & 1);
        }
    }

    fn encode_interval(&mut self, cum_low: u32, sym_freq: u32, total: u32) {
        let range = u64::from(self.high - self.low) + 1;
        let cum_high = u64::from(cum_low) + u64::from(sym_freq);
        let total_u64 = u64::from(total);
        let new_high = u64::from(self.low) + (range * cum_high) / total_u64 - 1;
        let new_low = u64::from(self.low) + (range * u64::from(cum_low)) / total_u64;
        self.high = u32::try_from(new_high).expect("high fits u16");
        self.low = u32::try_from(new_low).expect("low fits u16");

        loop {
            if (self.high & HALF) == (self.low & HALF) {
                let bit = (self.high >> 15) & 1;
                self.emit_bit_with_underflow(bit);
                self.high = ((self.high << 1) | 1) & INTERVAL_MASK;
                self.low = (self.low << 1) & INTERVAL_MASK;
            } else if (self.low & QUARTER) != 0 && (self.high & QUARTER) == 0 {
                self.underflow += 1;
                self.low = (self.low & NOT_THREE_QUARTER) << 1;
                self.high = (((self.high & NOT_THREE_QUARTER) << 1) | HALF | 1) & INTERVAL_MASK;
            } else {
                break;
            }
        }
    }

    fn write_uniform_symbol(&mut self, value: u32, range: u32) {
        assert!(value < range);
        if !self.compressed {
            let width = 32 - (range - 1).leading_zeros();
            self.write_raw_bits(value, u8::try_from(width).unwrap());
            return;
        }
        self.encode_interval(value, 1, range);
    }

    fn write_u32(&mut self, value: u32) {
        if !self.compressed {
            self.write_raw_bits(value, 32);
            return;
        }
        for shift in [0_u32, 8, 16, 24] {
            self.write_uniform_symbol((value >> shift) & 0xFF, 256);
        }
    }

    fn write_compressed_u32(&mut self, context: u32, value: u32) {
        if context >= STATIC_FULL {
            let bits = u8::try_from(context - STATIC_FULL).unwrap();
            self.write_raw_bits(value, bits);
            return;
        }
        if !self.compressed {
            self.write_raw_bits(value, 32);
            return;
        }
        let ctx = self.contexts.entry(context).or_default();
        let total = ctx.total();
        let seen = ctx.contains(value);
        if seen {
            let (cum_low, sym_freq) = ctx.lookup_symbol(Some(value));
            self.encode_interval(cum_low, sym_freq, total);
        } else {
            let (cum_low, sym_freq) = ctx.lookup_symbol(None);
            self.encode_interval(cum_low, sym_freq, total);
            self.write_u32(value);
        }
        self.contexts
            .get_mut(&context)
            .expect("context present")
            .add_symbol(value)
            .expect("test add_symbol");
    }

    fn write_compressed_i32(&mut self, sign_ctx: u32, mag_ctx: u32, value: i32) {
        let sign = u32::from(value < 0);
        let mag = value.unsigned_abs();
        if self.compressed {
            self.write_compressed_u32(sign_ctx, sign);
        } else {
            self.write_raw_bits(sign, 1);
        }
        self.write_compressed_u32(mag_ctx, mag);
    }

    fn finish(mut self) -> Vec<u8> {
        if self.compressed {
            self.underflow += 1;
            if self.low < QUARTER {
                self.emit_bit_with_underflow(0);
            } else {
                self.emit_bit_with_underflow(1);
            }
            for _ in 0..16 {
                self.emit_bit(0);
            }
        }
        if self.bits_filled > 0 {
            let remaining = 32 - self.bits_filled;
            self.bit_buf <<= remaining;
            let stored = self.bit_buf.reverse_bits();
            self.words.extend_from_slice(&stored.to_le_bytes());
        }
        self.words
    }
}

fn build_mesh_decl_with_shadings(
    name: &str,
    face_count: u32,
    pos_count: u32,
    norm_count: u32,
    shading_count: u32,
    inv_quant_pos: f32,
    inv_quant_norm: f32,
) -> Vec<u8> {
    let mut data = Vec::new();
    push_u3d_string(&mut data, name);
    push_u32(&mut data, 0);
    push_u32(&mut data, u32::from(norm_count == 0));
    push_u32(&mut data, face_count);
    push_u32(&mut data, pos_count);
    push_u32(&mut data, norm_count);
    push_u32(&mut data, 0);
    push_u32(&mut data, 0);
    push_u32(&mut data, 0);
    push_u32(&mut data, shading_count);
    for sid in 0..shading_count {
        push_u32(&mut data, 0);
        push_u32(&mut data, 0);
        push_u32(&mut data, sid);
    }
    push_u32(&mut data, pos_count);
    push_u32(&mut data, pos_count);
    // 3 * u32 quality factors + 5 * f32 inv quant + 3 * f32 resource params
    push_u32(&mut data, 100);
    push_u32(&mut data, 100);
    push_u32(&mut data, 100);
    push_f32(&mut data, inv_quant_pos);
    push_f32(&mut data, inv_quant_norm);
    push_f32(&mut data, 1.0);
    push_f32(&mut data, 1.0);
    push_f32(&mut data, 1.0);
    push_f32(&mut data, 1.0);
    push_f32(&mut data, 1.0);
    push_f32(&mut data, 1.0);
    push_u32(&mut data, 0);
    build_block(0xFFFF_FF31, &data, &[])
}

type TestFace = (u32, [u32; 3], Option<[u32; 3]>);
type TestMaterial<'a> = (&'a str, [f32; 3], [f32; 3], [f32; 3], [f32; 3], f32, f32);
type BoxGeometry = (Vec<[f32; 3]>, Vec<[f32; 3]>, Vec<TestFace>);

fn build_base_mesh_block(
    name: &str,
    positions: &[[f32; 3]],
    normals: &[[f32; 3]],
    faces: &[TestFace],
    compressed: bool,
) -> Vec<u8> {
    let mut data = Vec::new();
    push_u3d_string(&mut data, name);
    push_u32(&mut data, 0);
    push_u32(&mut data, u32::try_from(faces.len()).unwrap());
    push_u32(&mut data, u32::try_from(positions.len()).unwrap());
    push_u32(&mut data, u32::try_from(normals.len()).unwrap());
    push_u32(&mut data, 0);
    push_u32(&mut data, 0);
    push_u32(&mut data, 0);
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
    if compressed {
        let mut writer = TestBitStreamWriter::new(true);
        for &(sid, pos_tri, norm_tri) in faces {
            writer.write_compressed_u32(CTX_SHADING_ID, sid);
            for corner in 0..3 {
                writer.write_compressed_u32(CTX_BASE_POS_IDX, pos_tri[corner]);
                if let Some(nt) = norm_tri {
                    writer.write_compressed_u32(CTX_BASE_NORM_IDX, nt[corner]);
                }
            }
        }
        data.extend_from_slice(&writer.finish());
    } else {
        for &(sid, pos_tri, norm_tri) in faces {
            push_u32(&mut data, sid);
            for corner in 0..3 {
                push_u32(&mut data, pos_tri[corner]);
                if let Some(nt) = norm_tri {
                    push_u32(&mut data, nt[corner]);
                }
            }
        }
    }
    build_block(0xFFFF_FF3B, &data, &[])
}

fn build_material_block(materials: &[TestMaterial<'_>]) -> Vec<u8> {
    let mut data = Vec::new();
    push_u32(&mut data, u32::try_from(materials.len()).unwrap());
    for &(name, amb, diff, spec, emi, refl, opacity) in materials {
        push_u3d_string(&mut data, name);
        push_u32(&mut data, 0);
        for v in amb {
            push_f32(&mut data, v);
        }
        for v in diff {
            push_f32(&mut data, v);
        }
        for v in spec {
            push_f32(&mut data, v);
        }
        for v in emi {
            push_f32(&mut data, v);
        }
        push_f32(&mut data, refl);
        push_f32(&mut data, opacity);
    }
    build_block(0xFFFF_FF54, &data, &[])
}

fn build_lit_texture_shader_block(
    name: &str,
    material_name: &str,
    tex_name: Option<&str>,
) -> Vec<u8> {
    let mut data = Vec::new();
    push_u3d_string(&mut data, name);
    push_u32(&mut data, 0); // attributes
    push_f32(&mut data, 0.0); // alpha test ref
    push_u32(&mut data, 0); // alpha test func
    push_u32(&mut data, 0); // color blend func
    push_u32(&mut data, 0); // render pass flags
    push_u32(&mut data, u32::from(tex_name.is_some())); // shader channels
    push_u32(&mut data, 0); // alpha texture channels
    push_u3d_string(&mut data, material_name);
    if let Some(tname) = tex_name {
        push_u3d_string(&mut data, tname);
        push_f32(&mut data, 1.0); // intensity
        data.push(0); // blend_function
        data.push(0); // blend_source
        push_f32(&mut data, 1.0); // blend_constant
        data.push(0); // texture_mode
                      // Two 4x4 f32 identity matrices + u8 repeat
        let id_mat = identity_matrix_with_translation(0.0, 0.0, 0.0);
        for _ in 0..2 {
            for v in id_mat {
                push_f32(&mut data, v);
            }
        }
        data.push(0);
    }
    build_block(0xFFFF_FF53, &data, &[])
}

fn build_shading_modifier_block(chain_name: &str, shader_lists: &[&[&str]]) -> Vec<u8> {
    let mut data = Vec::new();
    push_u3d_string(&mut data, chain_name);
    push_u32(&mut data, 1); // chain_index
    push_u32(&mut data, 1); // shading_attributes: mesh group
    push_u32(&mut data, u32::try_from(shader_lists.len()).unwrap());
    for list in shader_lists {
        push_u32(&mut data, u32::try_from(list.len()).unwrap());
        for sname in *list {
            push_u3d_string(&mut data, sname);
        }
    }
    build_block(0xFFFF_FF45, &data, &[])
}

fn build_prim_decl_block(
    block_type: u32,
    name: &str,
    element_count: u32,
    pos_count: u32,
    norm_count: u32,
    inv_quant_pos: f32,
    inv_quant_norm: f32,
) -> Vec<u8> {
    let mut data = Vec::new();
    push_u3d_string(&mut data, name);
    push_u32(&mut data, 0);
    push_u32(&mut data, 0);
    push_u32(&mut data, element_count);
    push_u32(&mut data, pos_count);
    push_u32(&mut data, norm_count);
    push_f32(&mut data, inv_quant_pos);
    push_f32(&mut data, inv_quant_norm);
    build_block(block_type, &data, &[])
}

fn closed_box_geometry() -> BoxGeometry {
    // 10 x 10 x 10 unit box (volume = 1000 mm^3 with scale_to_mm = 1.0).
    let positions = vec![
        [0.0, 0.0, 0.0],
        [10.0, 0.0, 0.0],
        [10.0, 10.0, 0.0],
        [0.0, 10.0, 0.0],
        [0.0, 0.0, 10.0],
        [10.0, 0.0, 10.0],
        [10.0, 10.0, 10.0],
        [0.0, 10.0, 10.0],
    ];
    let normals = vec![
        [0.0, 0.0, -1.0],
        [0.0, 0.0, 1.0],
        [0.0, -1.0, 0.0],
        [0.0, 1.0, 0.0],
        [-1.0, 0.0, 0.0],
        [1.0, 0.0, 0.0],
    ];
    let faces = vec![
        (0, [0, 2, 1], Some([0, 0, 0])),
        (0, [0, 3, 2], Some([0, 0, 0])),
        (0, [4, 5, 6], Some([1, 1, 1])),
        (0, [4, 6, 7], Some([1, 1, 1])),
        (0, [0, 1, 5], Some([2, 2, 2])),
        (0, [0, 5, 4], Some([2, 2, 2])),
        (1, [2, 3, 7], Some([3, 3, 3])),
        (1, [2, 7, 6], Some([3, 3, 3])),
        (1, [0, 4, 7], Some([4, 4, 4])),
        (1, [0, 7, 3], Some([4, 4, 4])),
        (1, [1, 2, 6], Some([5, 5, 5])),
        (1, [1, 6, 5], Some([5, 5, 5])),
    ];
    (positions, normals, faces)
}

fn signed_mesh_volume(tess: &cadmpeg_ir::tessellation::Tessellation) -> f64 {
    let verts = tess.vertices();
    let mut vol = 0.0_f64;
    for [i0, i1, i2] in tess.triangles() {
        let a = verts[usize::try_from(i0).unwrap()].get();
        let b = verts[usize::try_from(i1).unwrap()].get();
        let c = verts[usize::try_from(i2).unwrap()].get();
        let cross_x = b.y * c.z - b.z * c.y;
        let cross_y = b.z * c.x - b.x * c.z;
        let cross_z = b.x * c.y - b.y * c.x;
        vol += (a.x * cross_x + a.y * cross_y + a.z * cross_z) / 6.0;
    }
    vol
}

#[test]
fn bitstream_roundtrips_static_dynamic_escapes_underflow_and_halving() {
    // 1. Static fixed-width context reads (`STATIC_FULL + N`).
    let mut raw_writer = TestBitStreamWriter::new(false);
    let static_cases: Vec<(u8, u32)> = vec![(1, 1), (3, 5), (8, 0xA5), (12, 0x7E3), (16, 0xBEEF)];
    for &(bits, val) in &static_cases {
        raw_writer.write_compressed_u32(STATIC_FULL + u32::from(bits), val);
    }
    let raw_bytes = raw_writer.finish();
    let budget = WorkBudget::new(MAX_AC_WORK);
    let mut raw_reader = BitStreamReader::new(&raw_bytes, false, &budget);
    for &(bits, expected) in &static_cases {
        assert_eq!(
            raw_reader
                .read_compressed_u32(STATIC_FULL + u32::from(bits))
                .expect("static decode"),
            expected
        );
    }

    // 2. Dynamic adaptive contexts with escapes, skewed frequencies (forcing E3
    //    underflow), and > 0x1FFF symbols (forcing histogram halving).
    let mut writer = TestBitStreamWriter::new(true);
    let mut expected_dynamic: Vec<(u32, u32)> = Vec::new();
    for i in 0..8_400_u32 {
        let sym = if i % 97 == 0 {
            i / 97
        } else if i % 13 == 0 {
            3
        } else {
            7
        };
        writer.write_compressed_u32(1, sym);
        expected_dynamic.push((1, sym));
        if i < 64 {
            let s2 = (i * 5) % 11;
            writer.write_compressed_u32(2, s2);
            expected_dynamic.push((2, s2));
        }
    }
    let bytes = writer.finish();
    assert!(!bytes.is_empty());

    let ac_budget = WorkBudget::new(MAX_AC_WORK);
    let mut reader = BitStreamReader::new(&bytes, true, &ac_budget);
    for (idx, &(ctx, expected)) in expected_dynamic.iter().enumerate() {
        let got = reader
            .read_compressed_u32(ctx)
            .unwrap_or_else(|e| panic!("failed at symbol {idx} (ctx {ctx}): {e}"));
        assert_eq!(got, expected, "mismatch at symbol {idx}");
    }
    assert!(reader.bytes_consumed() > 0);
}

#[test]
fn compressed_and_uncompressed_clod_base_mesh_decode_bit_identical_box() {
    let (positions, normals, faces) = closed_box_geometry();
    let decl = build_modifier_chain(
        "BoxMesh",
        1,
        &[build_mesh_decl_with_shadings(
            "BoxMesh",
            u32::try_from(faces.len()).unwrap(),
            u32::try_from(positions.len()).unwrap(),
            u32::try_from(normals.len()).unwrap(),
            2,
            0.01,
            0.01,
        )],
    );
    let node = build_modifier_chain(
        "BoxModel",
        0,
        &[build_model_node(
            "BoxModel",
            "",
            identity_matrix_with_translation(0.0, 0.0, 0.0),
            "BoxMesh",
            3,
        )],
    );

    let uncompressed_u3d = build_u3d_file(
        PROFILE_NO_COMPRESSION,
        Some(0.001),
        &[],
        &[node.clone(), decl.clone()],
        &[build_base_mesh_block(
            "BoxMesh", &positions, &normals, &faces, false,
        )],
    );
    let compressed_u3d = build_u3d_file(
        0,
        Some(0.001),
        &[],
        &[node, decl],
        &[build_base_mesh_block(
            "BoxMesh", &positions, &normals, &faces, true,
        )],
    );

    let uncomp = U3dCodec
        .decode(
            &mut Cursor::new(&uncompressed_u3d),
            &DecodeOptions::default(),
        )
        .expect("uncompressed box decodes");
    let comp = U3dCodec
        .decode(&mut Cursor::new(&compressed_u3d), &DecodeOptions::default())
        .expect("compressed box decodes");

    assert!(
        uncomp.report().losses.is_empty(),
        "{:?}",
        uncomp.report().losses
    );
    assert!(
        comp.report().losses.is_empty(),
        "{:?}",
        comp.report().losses
    );

    let ut = &uncomp.ir().model.tessellations[0];
    let ct = &comp.ir().model.tessellations[0];
    assert_eq!(ut.vertices(), ct.vertices());
    assert_eq!(ut.triangles(), ct.triangles());
    assert_eq!(ut.triangle_groups(), ct.triangle_groups());
    assert!((signed_mesh_volume(ut) - 1000.0).abs() < 1.0e-6);
    assert!((signed_mesh_volume(ct) - 1000.0).abs() < 1.0e-6);
}

#[test]
fn clod_progressive_mesh_refines_base_mesh_and_flags_omitted_texcoord_diffs() {
    let positions = vec![[0.0, 0.0, 0.0], [10.0, 0.0, 0.0], [0.0, 10.0, 0.0]];
    let normals = vec![[0.0, 0.0, 1.0]];
    let faces = vec![(0, [0, 1, 2], Some([0, 0, 0]))];

    let decl = build_modifier_chain(
        "ProgMesh",
        1,
        &[build_mesh_decl_with_shadings(
            "ProgMesh", 2, 4, 1, 1, 1.0, 1.0,
        )],
    );
    let base = build_base_mesh_block("ProgMesh", &positions, &normals, &faces, true);

    let mut prog_data = Vec::new();
    push_u3d_string(&mut prog_data, "ProgMesh");
    push_u32(&mut prog_data, 0);
    push_u32(&mut prog_data, 3); // res_start
    push_u32(&mut prog_data, 4); // res_end (1 vertex split)
    let mut writer = TestBitStreamWriter::new(true);
    writer.write_compressed_u32(CTX_PROG_SPLIT_IDX, 0); // split vertex 0
    writer.write_compressed_i32(CTX_PROG_SIGN, CTX_PROG_POS_DIFF, 10); // dx
    writer.write_compressed_i32(CTX_PROG_SIGN, CTX_PROG_POS_DIFF, 10); // dy
    writer.write_compressed_i32(CTX_PROG_SIGN, CTX_PROG_POS_DIFF, 0); // dz
    writer.write_compressed_u32(CTX_PROG_NORM_COUNT, 1); // 1 new normal
    writer.write_compressed_i32(CTX_PROG_SIGN, CTX_PROG_NORM_DIFF, 0);
    writer.write_compressed_i32(CTX_PROG_SIGN, CTX_PROG_NORM_DIFF, 0);
    writer.write_compressed_i32(CTX_PROG_SIGN, CTX_PROG_NORM_DIFF, 1);
    writer.write_compressed_u32(CTX_PROG_NEW_FACE_COUNT, 1); // 1 new face
    writer.write_compressed_u32(CTX_SHADING_ID, 0);
    writer.write_compressed_u32(CTX_BASE_POS_IDX, 1);
    writer.write_compressed_u32(CTX_BASE_NORM_IDX, 1);
    writer.write_compressed_u32(CTX_BASE_POS_IDX, 3);
    writer.write_compressed_u32(CTX_BASE_NORM_IDX, 1);
    writer.write_compressed_u32(CTX_BASE_POS_IDX, 2);
    writer.write_compressed_u32(CTX_BASE_NORM_IDX, 1);
    writer.write_compressed_u32(CTX_PROG_UPD_FACE_COUNT, 1); // 1 updated corner
    writer.write_compressed_u32(CTX_PROG_FACE_IDX, 0); // base face 0
    writer.write_compressed_u32(CTX_PROG_CORNER_SLOT, 0); // corner 0
    writer.write_compressed_u32(CTX_BASE_POS_IDX, 0); // keep pos 0
    writer.write_compressed_u32(CTX_BASE_NORM_IDX, 1); // update normal to norm 1
    writer.write_compressed_u32(CTX_PROG_TEX_FLAG, 1); // optional texcoord diff omitted
    prog_data.extend_from_slice(&writer.finish());
    let prog = build_block(0xFFFF_FF3C, &prog_data, &[]);

    let u3d = build_u3d_file(0, Some(0.001), &[], &[decl], &[base, prog]);
    let decoded = U3dCodec
        .decode(&mut Cursor::new(&u3d), &DecodeOptions::default())
        .expect("progressive mesh decodes");
    let tess = &decoded.ir().model.tessellations[0];
    assert_eq!(tess.vertex_count(), 4);
    assert_eq!(tess.triangle_count(), 2);
    assert_eq!(tess.triangles(), vec![[0, 1, 2], [1, 3, 2]]);
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|n| U3dLossCode::ProgressiveContinuationPending.matches(n)));
}

#[test]
fn point_set_and_line_set_decode_in_uncompressed_and_compressed_modes() {
    let pts: Vec<[i32; 3]> = vec![[1, 2, 3], [4, 5, 6], [7, 8, 9]];
    let pt_norms: Vec<[i32; 3]> = vec![[0, 0, 1], [0, 1, 0], [1, 0, 0]];
    let line_pts: Vec<[i32; 3]> = vec![[0, 0, 0], [10, 0, 0], [10, 10, 0]];
    let line_segs: Vec<(u32, u32, u32)> = vec![(0, 1, 0), (1, 2, 0), (2, 0, 0)];

    for compressed in [false, true] {
        let pt_decl = build_prim_decl_block(0xFFFF_FF36, "CloudA", 3, 3, 3, 1.0, 1.0);
        let ln_decl = build_prim_decl_block(0xFFFF_FF37, "WireA", 3, 3, 0, 1.0, 1.0);

        let mut pt_cont = Vec::new();
        push_u3d_string(&mut pt_cont, "CloudA");
        push_u32(&mut pt_cont, 0);
        push_u32(&mut pt_cont, 0);
        push_u32(&mut pt_cont, 3);
        push_u32(&mut pt_cont, 3);
        if compressed {
            let mut w = TestBitStreamWriter::new(true);
            let mut prev_p = [0_i32; 3];
            let mut prev_n = [0_i32; 3];
            for (p, n) in pts.iter().zip(pt_norms.iter()) {
                for axis in 0..3 {
                    let qp = p[axis];
                    w.write_compressed_i32(CTX_POINT_SIGN, CTX_POINT_POS_DIFF, qp - prev_p[axis]);
                    prev_p[axis] = qp;
                }
                for axis in 0..3 {
                    let qn = n[axis];
                    w.write_compressed_i32(CTX_POINT_SIGN, CTX_POINT_NORM_DIFF, qn - prev_n[axis]);
                    prev_n[axis] = qn;
                }
                w.write_compressed_u32(CTX_POINT_SHADING_ID, 0);
            }
            pt_cont.extend_from_slice(&w.finish());
        } else {
            for (p, n) in pts.iter().zip(pt_norms.iter()) {
                for v in *p {
                    push_f32(&mut pt_cont, f32::from(i16::try_from(v).unwrap()));
                }
                for v in *n {
                    push_f32(&mut pt_cont, f32::from(i16::try_from(v).unwrap()));
                }
                push_u32(&mut pt_cont, 0);
            }
        }
        let pt_block = build_block(0xFFFF_FF3E, &pt_cont, &[]);

        let mut ln_cont = Vec::new();
        push_u3d_string(&mut ln_cont, "WireA");
        push_u32(&mut ln_cont, 0);
        push_u32(&mut ln_cont, 0);
        push_u32(&mut ln_cont, 3);
        push_u32(&mut ln_cont, 3);
        push_u32(&mut ln_cont, 3);
        if compressed {
            let mut w = TestBitStreamWriter::new(true);
            let mut prev = [0_i32; 3];
            for p in &line_pts {
                for axis in 0..3 {
                    let qp = p[axis];
                    w.write_compressed_i32(CTX_LINE_SIGN, CTX_LINE_POS_DIFF, qp - prev[axis]);
                    prev[axis] = qp;
                }
            }
            for &(s, e, sid) in &line_segs {
                w.write_compressed_u32(CTX_LINE_SEG_START, s);
                w.write_compressed_u32(CTX_LINE_SEG_END, e);
                w.write_compressed_u32(CTX_LINE_SHADING_ID, sid);
            }
            ln_cont.extend_from_slice(&w.finish());
        } else {
            for p in &line_pts {
                for v in *p {
                    push_f32(&mut ln_cont, f32::from(i16::try_from(v).unwrap()));
                }
            }
            for &(s, e, sid) in &line_segs {
                push_u32(&mut ln_cont, s);
                push_u32(&mut ln_cont, e);
                push_u32(&mut ln_cont, sid);
            }
        }
        let ln_block = build_block(0xFFFF_FF3F, &ln_cont, &[]);

        let flags = if compressed {
            0
        } else {
            PROFILE_NO_COMPRESSION
        };
        let u3d = build_u3d_file(
            flags,
            Some(0.001),
            &[],
            &[pt_decl, ln_decl],
            &[pt_block, ln_block],
        );
        let decoded = U3dCodec
            .decode(&mut Cursor::new(&u3d), &DecodeOptions::default())
            .expect("point and line sets decode");
        assert!(
            decoded.report().losses.is_empty(),
            "{:?}",
            decoded.report().losses
        );
        assert_eq!(decoded.ir().model.point_clouds.len(), 1);
        let cloud = &decoded.ir().model.point_clouds[0];
        assert_eq!(cloud.positions.len(), 3);
        assert_eq!(cloud.normals.len(), 3);
        assert_eq!(decoded.ir().geometry.bodies.len(), 1);
        assert_eq!(decoded.ir().geometry.bodies[0].kind, BodyKind::Wire);
        assert_eq!(decoded.ir().geometry.edges.len(), 3);
    }
}

#[test]
fn two_material_scene_binds_distinct_triangle_group_appearances_in_u3d_and_pdf() {
    let (positions, normals, faces) = closed_box_geometry();
    let group = build_modifier_chain(
        "Root",
        0,
        &[build_group_node(
            "Root",
            "",
            identity_matrix_with_translation(0.0, 0.0, 0.0),
        )],
    );
    let model = build_modifier_chain(
        "TwoMatModel",
        0,
        &[
            build_model_node(
                "TwoMatModel",
                "Root",
                identity_matrix_with_translation(0.0, 0.0, 0.0),
                "TwoMatMesh",
                3,
            ),
            build_shading_modifier_block("TwoMatModel", &[&["RedShader"], &["BlueShader"]]),
        ],
    );
    let decl = build_modifier_chain(
        "TwoMatMesh",
        1,
        &[build_mesh_decl_with_shadings(
            "TwoMatMesh",
            u32::try_from(faces.len()).unwrap(),
            u32::try_from(positions.len()).unwrap(),
            u32::try_from(normals.len()).unwrap(),
            2,
            0.01,
            0.01,
        )],
    );
    let mats = build_material_block(&[
        (
            "RedMat",
            [0.1, 0.0, 0.0],
            [0.85, 0.1, 0.1],
            [0.9, 0.9, 0.9],
            [0.0, 0.0, 0.0],
            0.6,
            1.0,
        ),
        (
            "BlueMat",
            [0.0, 0.0, 0.1],
            [0.1, 0.25, 0.9],
            [0.5, 0.5, 0.5],
            [0.0, 0.0, 0.0],
            0.2,
            0.75,
        ),
    ]);
    let red_shader = build_lit_texture_shader_block("RedShader", "RedMat", None);
    let blue_shader = build_lit_texture_shader_block("BlueShader", "BlueMat", None);
    let base = build_base_mesh_block("TwoMatMesh", &positions, &normals, &faces, true);

    let u3d = build_u3d_file(
        0,
        Some(0.001),
        &[],
        &[group, model, decl, mats, red_shader, blue_shader],
        &[base],
    );
    let pdf = build_3d_pdf_annotation(&u3d, true);

    for payload in [u3d, pdf] {
        let decoded = U3dCodec
            .decode(&mut Cursor::new(&payload), &DecodeOptions::default())
            .expect("two-material scene decodes");
        assert!(
            decoded.report().losses.is_empty(),
            "{:?}",
            decoded.report().losses
        );
        assert_eq!(decoded.ir().model.appearances.len(), 2);
        assert_eq!(decoded.ir().model.tessellations.len(), 1);
        assert_eq!(
            decoded.ir().model.tessellations[0].triangle_groups().len(),
            2
        );
        assert_eq!(decoded.ir().model.appearance_bindings.len(), 2);
        assert!(decoded
            .ir()
            .model
            .appearance_bindings
            .iter()
            .all(|b| matches!(b.target.entity, AppearanceTarget::TriangleGroup { .. })));
    }
}

#[test]
fn hostile_and_truncated_arithmetic_streams_fail_cleanly_without_panic() {
    let decl = build_modifier_chain(
        "BadMesh",
        1,
        &[build_mesh_decl_with_shadings(
            "BadMesh", 2, 3, 0, 1, 1.0, 1.0,
        )],
    );
    let mut bad_base = Vec::new();
    push_u3d_string(&mut bad_base, "BadMesh");
    push_u32(&mut bad_base, 0);
    push_u32(&mut bad_base, 2); // 2 faces
    push_u32(&mut bad_base, 3); // 3 positions
    push_u32(&mut bad_base, 0);
    push_u32(&mut bad_base, 0);
    push_u32(&mut bad_base, 0);
    push_u32(&mut bad_base, 0);
    for &[x, y, z] in &[[0.0_f32, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]] {
        push_f32(&mut bad_base, x);
        push_f32(&mut bad_base, y);
        push_f32(&mut bad_base, z);
    }
    bad_base.extend_from_slice(&[0xFF, 0x00]); // truncated corrupt bitstream
    let bad_block = build_block(0xFFFF_FF3B, &bad_base, &[]);
    let u3d = build_u3d_file(0, Some(0.001), &[], &[decl], &[bad_block]);

    let decoded = U3dCodec
        .decode(&mut Cursor::new(&u3d), &DecodeOptions::default())
        .expect("corrupt AC block emits loss instead of panicking");
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|n| U3dLossCode::MeshUnreadable.matches(n)));

    // Direct tight work budget refusal on BitStreamReader.
    let tight = WorkBudget::new(2);
    let mut reader = BitStreamReader::new(&[0_u8; 32], true, &tight);
    assert!(reader.read_compressed_u32(1).is_err());

    // Unbound texture layer in Lit Texture Shader emits ShadingResourcesPending.
    let tex_shader = build_lit_texture_shader_block("TexShader", "Steel", Some("RustTex"));
    let mats = build_material_block(&[(
        "Steel",
        [0.1, 0.1, 0.1],
        [0.6, 0.6, 0.6],
        [0.9, 0.9, 0.9],
        [0.0, 0.0, 0.0],
        0.5,
        1.0,
    )]);
    let tex_u3d = build_u3d_file(0, Some(0.001), &[], &[mats, tex_shader], &[]);
    let tex_decoded = U3dCodec
        .decode(&mut Cursor::new(&tex_u3d), &DecodeOptions::default())
        .expect("shader with unbound texture decodes");
    assert_eq!(tex_decoded.ir().model.appearances.len(), 1);
    assert!(tex_decoded
        .report()
        .losses
        .iter()
        .any(|n| U3dLossCode::ShadingResourcesPending.matches(n)));
    let _ = U3dBlockKind::LitTextureShader;
}
