// SPDX-License-Identifier: Apache-2.0
//! Synthetic bitstream tests for plain meshes, compressed meshes, wires,
//! markups, Huffman arrays, and malformed-count refusal.

#![allow(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss,
    clippy::manual_is_multiple_of,
    reason = "The bit writer of the fixtures packs small constants."
)]

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};

use crate::bits::schema::SchemaTable;
use crate::bits::{BitError, BitReader};
use crate::loss::PrcLossCode;
use crate::model::common::prc_type;
use crate::model::tess::{
    BinaryTextureData, CompressedTextureParameter, Tess3dCompressed, TessItem,
};
use crate::read::common::ReadCtx;
use crate::test_writer::BitWriter;

use super::arrays::{
    decode_huffman_u16, read_compressed_index_array, read_compressed_int_array,
    read_unsigned_u8_array,
};
use super::compressed::MISSING_UV_INDEX;
use super::markup::{decode_markup_tess, MarkupBlockMode, MarkupCommand};
use super::plain::{compute_face_starts, parse_face_primitives};
use super::{decode_compressed_tess, decode_wire_polylines, read_file_structure_tessellation};

struct LsbWriter {
    bytes: Vec<u8>,
    acc: u64,
    nbits: u32,
}

impl LsbWriter {
    fn new() -> Self {
        Self {
            bytes: Vec::new(),
            acc: 0,
            nbits: 0,
        }
    }

    fn push(&mut self, val: u64, width: u32) {
        self.acc |= val << self.nbits;
        self.nbits += width;
        while self.nbits >= 8 {
            self.bytes.push((self.acc & 0xFF) as u8);
            self.acc >>= 8;
            self.nbits -= 8;
        }
    }

    fn finish_words(mut self) -> (Vec<u8>, u32) {
        let mut total_bits = self.bytes.len() * 8 + self.nbits as usize;
        if self.nbits > 0 {
            self.bytes.push((self.acc & 0xFF) as u8);
        }
        while self.bytes.len() % 4 != 0 {
            self.bytes.push(0);
        }
        if total_bits == 0 {
            return (Vec::new(), 0);
        }
        let rem = (total_bits % 32) as u32;
        if rem == 0 {
            total_bits = 32;
        } else {
            total_bits = rem as usize;
        }
        (self.bytes, total_bits as u32)
    }
}

fn write_single_symbol_huffman(w: &mut BitWriter, sym: u64, width: u32, count: u32) {
    w.write_bool(true); // compressed
    let mut lw = LsbWriter::new();
    lw.push(1, width + 1); // leaf_count = 1
    lw.push(1, 8); // max_code_len = 1
    lw.push(sym, width); // symbol
    lw.push(0, 1); // code_len = 0 (sole leaf)
    lw.push(u64::from(count), 32);
    let (block, bits_last) = lw.finish_words();
    let word_count = (block.len() / 4) as u32;
    w.write_u32(word_count);
    for b in block {
        w.write_u8(b);
    }
    w.write_u32(bits_last);
}

fn write_plain_u8_array(w: &mut BitWriter, vals: &[u8]) {
    w.write_bool(false);
    w.write_u32(vals.len() as u32);
    for &v in vals {
        w.write_u8(v);
    }
}

fn write_plain_compressed_ints(w: &mut BitWriter, vals: &[i32]) {
    // Store each signed integer with fixed sign-magnitude width 8.
    let widths: Vec<u8> = vec![8; vals.len()];
    write_plain_u8_array(w, &widths);
    for &v in vals {
        if v < 0 {
            w.write_bool(true);
            w.write_bits((-v) as u32, 7);
        } else {
            w.write_bool(false);
            w.write_bits(v as u32, 7);
        }
    }
}

fn write_plain_compressed_indices(w: &mut BitWriter, vals: &[u32], has_comp_bit: bool) {
    let mut prev: i32 = 0;
    let mut deltas = Vec::with_capacity(vals.len());
    for &v in vals {
        deltas.push(v as i32 - prev);
        prev = v as i32;
    }
    if has_comp_bit {
        w.write_bool(false);
    }
    w.write_u32(deltas.len() as u32);
    for i in 0..deltas.len() {
        let step: i8 = if i == 0 { 8 } else { 0 };
        w.write_i8(step);
    }
    for d in deltas {
        if d < 0 {
            w.write_bool(true);
            w.write_bits((-d) as u32, 7);
        } else {
            w.write_bool(false);
            w.write_bits(d as u32, 7);
        }
    }
}

fn run_tess_reader(bytes: &[u8], auth_ver: u32) -> crate::model::tess::FileStructureTessellation {
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::default())
        .expect("decode ctx");
    let mut schema = SchemaTable::empty();
    let mut rctx = ReadCtx::new(auth_ver, &mut schema, &ctx);
    let mut reader = BitReader::new(bytes);
    let parsed = read_file_structure_tessellation(&mut reader, &mut rctx)
        .expect("read tessellation section");
    assert_eq!(reader.trailing_nonzero_bits(), 0);
    parsed
}

#[test]
fn huffman_and_int_arrays_round_trip() {
    let mut w = BitWriter::new();
    write_single_symbol_huffman(&mut w, 3, 2, 5);
    write_plain_compressed_ints(&mut w, &[-42, 0, 17, 100]);
    write_plain_compressed_indices(&mut w, &[0, 2, 2, 5, 1], true);
    let bytes = w.finish();
    let mut r = BitReader::new(&bytes);
    assert_eq!(
        read_unsigned_u8_array(&mut r, None, true, 2, true).expect("u8"),
        vec![3, 3, 3, 3, 3]
    );
    assert_eq!(
        read_compressed_int_array(&mut r, None).expect("ints"),
        vec![-42, 0, 17, 100]
    );
    assert_eq!(
        read_compressed_index_array(&mut r, None, true, true).expect("idx"),
        vec![0, 2, 2, 5, 1]
    );
    assert_eq!(r.trailing_nonzero_bits(), 0);
}

#[test]
fn huffman_rejects_sole_leaf_beside_other_leaves() {
    let mut lw = LsbWriter::new();
    lw.push(2, 9); // leaf_count = 2 (8-bit symbol)
    lw.push(2, 8); // max_code_len = 2
    lw.push(7, 8); // leaf 0 symbol
    lw.push(0, 2); // code_len = 0 (invalid beside leaf 1)
    lw.push(9, 8); // leaf 1 symbol
    lw.push(1, 2); // code_len = 1
    lw.push(0, 1); // code = 0
    lw.push(1, 32);
    let (block, _) = lw.finish_words();
    assert!(matches!(
        decode_huffman_u16(&block, block.len() * 8, 8, None),
        Err(BitError::Invalid { .. })
    ));
}

#[test]
fn plain_face_flags_cover_triangles_strips_fans_and_reject_polyface() {
    // 0x0002: plain triangle (1 tri)
    let p_tri = parse_face_primitives(0x0002, &[1], 0, true, 0).expect("tri");
    assert_eq!(p_tri[0].stride, 2);
    assert_eq!(p_tri[0].index_count, 6);

    // 0x0020: one-normal triangle (shared normal index + 3 point indices)
    let p_one = parse_face_primitives(0x0020, &[1], 0, true, 0).expect("one-normal tri");
    assert_eq!(p_one[0].shared_normal, Some(0));
    assert_eq!(p_one[0].index_count, 4);

    // 0x0040: one-normal fan with SINGLE_NORMAL_FLAG set
    let p_fan_s = parse_face_primitives(0x0040, &[1, 0x4000_0004], 0, true, 0).expect("fan single");
    assert_eq!(p_fan_s[0].shared_normal, Some(0));
    assert!(!p_fan_s[0].normal_per_triangle);
    assert_eq!(p_fan_s[0].index_count, 5);

    // 0x0040: one-normal fan without SINGLE_NORMAL_FLAG -> normal per triangle
    let p_fan_pt = parse_face_primitives(0x0040, &[1, 4], 0, true, 0).expect("fan per tri");
    assert_eq!(p_fan_pt[0].shared_normal, None);
    assert!(p_fan_pt[0].normal_per_triangle);
    assert_eq!(p_fan_pt[0].index_count, 8);

    // 0x0800: textured strip with 2 UV channels
    let p_strip = parse_face_primitives(0x0800, &[1, 4], 3, true, 2).expect("tex strip");
    assert_eq!(p_strip[0].stride, 4); // n + uv0 + uv1 + p
    assert_eq!(p_strip[0].start, 3);
    assert_eq!(p_strip[0].index_count, 16);

    // Reserved polyface bit 0x0001 must fail
    assert!(matches!(
        parse_face_primitives(0x0001, &[1], 0, true, 0),
        Err(BitError::Unsupported { .. })
    ));
}

#[test]
fn plain_tess_3d_reads_unsorted_must_calculate_normals_and_vertex_colors() {
    let mut w = BitWriter::new();
    let mut cur = String::new();
    w.write_u32(prc_type::ASM_FILE_STRUCTURE_TESSELLATION);
    w.write_content_prc_base("Tess", &mut cur);
    w.write_u32(1); // 1 item
    w.write_u32(prc_type::TESS_3D);
    w.write_bool(false); // is_calculated
    let coords = [0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 1.0, 1.0, 0.0];
    w.write_u32(coords.len() as u32);
    for c in coords {
        w.write_double(c);
    }
    w.write_bool(true); // has_faces
    w.write_bool(false); // has_loops (>= 7039)
    w.write_bool(true); // must_calculate_normals (>= 7047)
    w.write_i8(0); // recalc flags
    w.write_double(45.0); // crease angle in degrees
    w.write_u32(0); // normal_coordinates empty
    w.write_u32(0); // wire_indices empty
    let tri_idx = [0u32, 3, 6, 3, 9, 6];
    w.write_u32(tri_idx.len() as u32);
    for i in tri_idx {
        w.write_u32(i);
    }
    w.write_u32(2); // 2 faces with intentionally reversed start_triangulated
                    // Face 0 (stored offset 6, logically second)
    w.write_u32(prc_type::TESS_FACE);
    w.write_u32(0); // line_attributes
    w.write_u32(0); // start_of_wire_data
    w.write_u32(0); // sizes_wire
    w.write_u32(0x0002); // triangles
    w.write_u32(6); // unsorted stored start
    w.write_u32(1); // triangulated_data len
    w.write_u32(1); // 1 triangle
    w.write_u32(0); // num tex idx
    w.write_bool(false); // no vertex colors
                         // Face 1 (stored offset 0, logically first, with RGB vertex colors)
    w.write_u32(prc_type::TESS_FACE);
    w.write_u32(0);
    w.write_u32(0);
    w.write_u32(0);
    w.write_u32(0x0002);
    w.write_u32(0);
    w.write_u32(1);
    w.write_u32(1);
    w.write_u32(0);
    w.write_bool(true); // has vertex colors
    w.write_bool(false); // RGB
    w.write_bool(false); // not optimized
    w.write_u8(255);
    w.write_u8(0);
    w.write_u8(0); // pt 0 red
    w.write_bool(true); // pt 1 same
    w.write_bool(false); // pt 2 different
    w.write_u8(0);
    w.write_u8(255);
    w.write_u8(0);
    w.write_u32(0); // tex coords
    w.write_user_data(&[]);

    let parsed = run_tess_reader(&w.finish(), 8137);
    assert_eq!(parsed.items.len(), 1);
    let TessItem::Solid(solid) = &parsed.items[0] else {
        panic!("expected plain Tess3d");
    };
    assert_eq!(solid.crease_angle, Some(45.0));
    // Recomputed starts put face 1 at 0 and face 0 at 3 (no normal slots).
    assert_eq!(compute_face_starts(solid).expect("starts"), vec![3, 0]);
    let vc = solid.faces[1].vertex_colors.as_ref().expect("vc");
    assert_eq!(vc.bytes, vec![255, 0, 0, 255, 0, 0, 0, 255, 0]);
}

#[test]
fn compressed_tess_decodes_geometry_fallback_frame_colors_and_truncated_uv() {
    // A seed triangle (0,0,0), (2,0,0), (1,1,0) and a second triangle attached
    // through the gate its first edge-status bit opens.
    let tess = Tess3dCompressed {
        has_faces: true,
        tolerance: 1.0,
        origin: Some([0.0, 0.0, 0.0]),
        points: vec![
            0, 0, 0, // pt 0 = (0,0,0)
            2, 0, 0, // pt 1 = (2,0,0)
            0, 1, 0, // pt 2 = mid(0,1) + (0,1,0) = (1,1,0)
            0, -1, 0, // pt 3 apex in the frame of the gate
        ],
        edge_status: vec![1, 0],
        triangle_faces: vec![0, 1],
        point_is_reference: vec![false, false, false, false],
        point_references: vec![],
        must_recalculate_normals: true,
        normal_is_reversed: vec![true, false],
        crease_angle: Some(20.0),
        normal_recalculation_flags: Some(0),
        normal_angle_number_of_bits: None,
        normal_binary_data: vec![],
        normal_angles: vec![],
        is_face_planar: vec![],
        point_color_on_face: Some(vec![true, false]),
        point_colors: vec![
            1, 255, 0, 0, 128, // corner 0 RGBA
            0, 0, 255, 0, 0, // corner 1 RGB (alpha -> 255)
            0, 0, 0, 255, 0, // corner 2 RGB
        ],
        multi_line_attr_on_face: None,
        line_attributes: vec![2, 5],
        texture: Some(CompressedTextureParameter {
            binary: BinaryTextureData {
                // Only 4 bits present for 6 corners -> triggers incomplete UV loss
                // while retaining the first 4 decoded corners.
                data: vec![0, 0, 0, 0],
                last_integer_used_bit_number: 4,
            },
            references: vec![],
            tolerance: 0.01,
            parameters: vec![0.0, 0.0, 1.0, 0.0, 0.5, 1.0, 0.25, 0.25],
        }),
        all_faces_have_texture: true,
        face_has_texture: vec![],
        behaviors: Some(vec![1, 3]),
    };
    let geom = decode_compressed_tess(&tess).expect("decode compressed");
    assert_eq!(geom.points.len(), 4);
    assert_eq!(geom.triangles.len(), 2);
    assert_eq!(geom.points[0], [0.0, 0.0, 0.0]);
    assert_eq!(geom.points[1], [2.0, 0.0, 0.0]);
    assert_eq!(geom.points[2], [1.0, 1.0, 0.0]);
    assert!(geom.texture_incomplete);
    assert_eq!(geom.corner_uvs[0], [0, 1, 2]);
    assert_eq!(geom.corner_uvs[1][2], MISSING_UV_INDEX);
    assert!(!geom.colors_dropped);
    assert_eq!(
        geom.corner_colors[0],
        [[255, 0, 0, 128], [0, 255, 0, 255], [0, 0, 255, 255]]
    );

    // No used bit stated for the last word means that the word is full, so its
    // bits reach every corner.
    let mut full_word = tess.clone();
    if let Some(texture) = full_word.texture.as_mut() {
        texture.binary.last_integer_used_bit_number = 0;
        texture.parameters = vec![0.0; 12];
    }
    let geom = decode_compressed_tess(&full_word).expect("decode full word");
    let mut corners = geom.corner_uvs.concat();
    corners.sort_unstable();
    assert_eq!(corners, [0, 1, 2, 3, 4, 5]);

    // The second status bit opens the other new edge.
    let mut tess_gate = tess.clone();
    tess_gate.edge_status = vec![2, 0];
    tess_gate.point_is_reference = vec![false, false, false, false];
    tess_gate.point_references = vec![];
    tess_gate.texture = None;
    tess_gate.point_color_on_face = None;
    tess_gate.point_colors = vec![];
    tess_gate.line_attributes = vec![];
    tess_gate.behaviors = None;
    let g2 = decode_compressed_tess(&tess_gate).expect("gate decode");
    assert_eq!(g2.triangles.len(), 2);
}

#[test]
fn wire_decodes_closed_continuous_and_segment_colors() {
    let mut w = BitWriter::new();
    let mut cur = String::new();
    w.write_u32(prc_type::ASM_FILE_STRUCTURE_TESSELLATION);
    w.write_content_prc_base("Tess", &mut cur);
    w.write_u32(1);
    w.write_u32(prc_type::TESS_3D_WIRE);
    w.write_bool(false);
    let coords = [0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 1.0, 1.0, 0.0, 2.0, 1.0, 0.0];
    w.write_u32(coords.len() as u32);
    for c in coords {
        w.write_double(c);
    }
    // Element 0: closing triangle (0, 1, 2) -> 4 color pts, 3 segments
    // Element 1: continuous run adding point 3 -> 1 color pt, 0 segments
    let wire_idx = [0x1000_0003u32, 0, 3, 6, 0x2000_0001u32, 9];
    w.write_u32(wire_idx.len() as u32);
    for i in wire_idx {
        w.write_u32(i);
    }
    w.write_bool(true); // has vertex colors
    w.write_bool(false); // RGB
    w.write_bool(true); // segment colors
    w.write_bool(false); // not optimized
                         // 3 segment colors for element 0
    w.write_u8(200);
    w.write_u8(100);
    w.write_u8(50);
    w.write_bool(true);
    w.write_bool(true);
    w.write_user_data(&[]);

    let parsed = run_tess_reader(&w.finish(), 8137);
    let TessItem::Wire(wire) = &parsed.items[0] else {
        panic!("expected wire");
    };
    let polys = decode_wire_polylines(wire).expect("decode wire");
    assert_eq!(polys.len(), 2);
    assert!(polys[0].is_closing);
    assert_eq!(polys[0].points.len(), 4);
    assert_eq!(polys[0].points[0], polys[0].points[3]);
    assert_eq!(polys[0].segment_colors.len(), 3);
    assert!(polys[1].is_continuous);
    assert_eq!(polys[1].points, vec![[0.0, 0.0, 0.0], [2.0, 1.0, 0.0]]);
}

#[test]
fn markup_decodes_nested_matrices_frame_draw_color_font_text_and_unsupported() {
    let mut w = BitWriter::new();
    let mut cur = String::new();
    w.write_u32(prc_type::ASM_FILE_STRUCTURE_TESSELLATION);
    w.write_content_prc_base("Tess", &mut cur);
    w.write_u32(1);
    w.write_u32(prc_type::TESS_MARKUP);
    w.write_bool(false);

    // Outer translate (+10, 0, 0), inner translate (0, +5, 0), FrameDraw origin (1,2,3),
    // Text (2 doubles: w=4, h=2), MatrixEnd, MatrixEnd, FrameDrawEnd.
    let mut coords = Vec::new();
    let m1 = [
        1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 10.0, 0.0, 0.0, 1.0,
    ];
    let m2 = [
        1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 5.0, 0.0, 1.0,
    ];
    coords.extend_from_slice(&m1);
    coords.extend_from_slice(&m2);
    coords.extend_from_slice(&[1.0, 2.0, 3.0]); // FrameDraw origin
    coords.extend_from_slice(&[4.0, 2.0]); // Text w, h

    let codes: Vec<u32> = vec![
        0x0800_0001,
        21, // MatrixStart (declares extra doubles covering block)
        0x0800_0001,
        21, // Nested MatrixStart
        0x0400_0001 | (7 << 21),
        5, // FrameDrawStart (origin + text doubles)
        0x0400_0001 | (11 << 21),
        0,
        9, // Color raw=9 -> idx 3
        0x0400_0001 | (13 << 21),
        0,
        2, // Font index 2 (1-based)
        0x0400_0001 | (14 << 21),
        2,
        0, // Text string 0
        0x0400_0000 | (25 << 21),
        0, // Unsupported extra data type 25
        0x0400_0000 | (7 << 21),
        0, // FrameDrawEnd
        0x0800_0000,
        0, // MatrixEnd
        0x0800_0000,
        0, // MatrixEnd
    ];
    w.write_u32(coords.len() as u32);
    for c in coords {
        w.write_double(c);
    }
    w.write_u32(codes.len() as u32);
    for c in codes {
        w.write_u32(c);
    }
    w.write_u32(1); // 1 string
    w.write_string("LABEL-A");
    w.write_string("MarkupLabel");
    w.write_i8(0);
    w.write_user_data(&[]);

    let parsed = run_tess_reader(&w.finish(), 8137);
    let TessItem::Markup(mk) = &parsed.items[0] else {
        panic!("expected markup");
    };
    let mut losses = Vec::new();
    let content = decode_markup_tess(mk, &mut losses).expect("decode markup");
    assert_eq!(content.unclosed_matrices, 0);
    assert_eq!(content.unclosed_modes, 0);
    assert_eq!(content.trailing_doubles, 0);
    assert_eq!(content.unsupported_entities, 1);
    assert!(losses
        .iter()
        .any(|n| PrcLossCode::TessellationMarkupEntityUnsupported.matches(n)));
    assert!(matches!(
        content.commands[3],
        MarkupCommand::Color {
            color_index: Some(3),
            raw_index: 9
        }
    ));
    assert!(matches!(
        content.commands[4],
        MarkupCommand::Font { font_index: 2 }
    ));
    let MarkupCommand::Text {
        text,
        origin,
        transform,
        mode,
        ..
    } = &content.commands[5]
    else {
        panic!("expected text command");
    };
    assert_eq!(text.as_deref(), Some("LABEL-A"));
    assert_eq!(*origin, [1.0, 2.0, 3.0]);
    assert_eq!(*mode, MarkupBlockMode::FrameDraw);
    assert_eq!(
        [transform[12], transform[13], transform[14]],
        [10.0, 5.0, 0.0]
    );
}

#[test]
fn oversized_count_is_refused_and_bad_entry_reports_rest_unread() {
    // Oversized item count fails before allocating.
    let mut bad = BitWriter::new();
    let mut cur = String::new();
    bad.write_u32(prc_type::ASM_FILE_STRUCTURE_TESSELLATION);
    bad.write_content_prc_base("Tess", &mut cur);
    bad.write_u32(10_000_000);
    let bytes = bad.finish();
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::default())
        .expect("decode ctx");
    let mut schema = SchemaTable::empty();
    let mut rctx = ReadCtx::new(8137, &mut schema, &ctx);
    let mut r = BitReader::new(&bytes);
    assert!(matches!(
        read_file_structure_tessellation(&mut r, &mut rctx),
        Err(BitError::Truncated { .. })
    ));

    // An unknown type on the first of two entries leaves both unread.
    let mut unknown = BitWriter::new();
    let mut cur2 = String::new();
    unknown.write_u32(prc_type::ASM_FILE_STRUCTURE_TESSELLATION);
    unknown.write_content_prc_base("Tess", &mut cur2);
    unknown.write_u32(2);
    unknown.write_u32(999);
    let bytes2 = unknown.finish();
    let arena2 = DecodeArena::new();
    let (ctx2, _) = DecodeContext::from_root_bytes(&bytes2, &arena2, &DecodePolicy::default())
        .expect("decode ctx");
    let mut schema2 = SchemaTable::empty();
    let mut rctx2 = ReadCtx::new(8137, &mut schema2, &ctx2);
    let mut r2 = BitReader::new(&bytes2);
    let section = read_file_structure_tessellation(&mut r2, &mut rctx2).expect("recover");
    assert!(section.items.is_empty());
    assert_eq!(section.unread.expect("unread entries").count, 2);
}
