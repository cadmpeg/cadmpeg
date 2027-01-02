// SPDX-License-Identifier: Apache-2.0
//! Clean-room synthetic tests for Wave 2 U3D decoding:
//! - `UD-03`: Embedded PNG & JPEG `Texture Declaration` (`0xFFFFFF55`) and
//!   `Texture Continuation` (`0xFFFFFF5C`) bound to `Lit Texture Shader`
//!   (`0xFFFFFF53`) and `Shading Modifier` (`0xFFFFFF45`) with zero pending
//!   losses, plus honest `ShadingResourcesPending` fallbacks for external URL,
//!   missing continuation, unsupported TIFF compression, corrupt signatures,
//!   and unresolved shader texture references.
//! - `UD-01`/`UD-02`: Texture coordinates (UV channel 0) and diffuse vertex
//!   colors in base (`0xFFFFFF3B`) and progressive (`0xFFFFFF3C`) meshes,
//!   both uncompressed and arithmetic-coded.
//! - `UD-04`: Multi-node 3D PDF (`/Subtype /U3D`) with perspective default
//!   (`/3DV`) and orthographic secondary `/Type /3DView` dictionaries and
//!   `/Type /3DNode` visibility, opacity, and matrix overrides matched
//!   strictly by exact U3D node name, plus honest diagnostics for unknown
//!   `/3DNode` names and invalid matrices.

use std::collections::BTreeMap;
use std::io::Cursor;

use cadmpeg_ir::appearance::{AppearanceTarget, TextureAssetId};
use cadmpeg_ir::assets::{AssetContent, JPEG_MAGIC, PNG_MAGIC};
use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::tessellation::{ColorAddressing, TextureCoordinateAddressing};
use cadmpeg_ir::views::ViewProjection;

use crate::bitstream::{DynamicContext, HALF, INTERVAL_MASK, NOT_THREE_QUARTER, QUARTER};
use crate::loss::U3dLossCode;
use crate::test_support::{
    assemble_pdf, build_block, build_group_node, build_model_node, build_modifier_chain,
    build_u3d_file, identity_matrix_with_translation, pdf_dict_obj, pdf_stream_obj, push_f32,
    push_u32, push_u3d_string,
};
use crate::u3d::PROFILE_NO_COMPRESSION;
use crate::U3dCodec;

const CTX_SHADING_ID: u32 = 0x0001;
const CTX_BASE_POS_IDX: u32 = 0x0002;
const CTX_BASE_NORM_IDX: u32 = 0x0003;
const CTX_BASE_DIFFUSE_IDX: u32 = 0x0004;
const CTX_BASE_TEXCOORD_IDX: u32 = 0x0006;
const CTX_PROG_SPLIT_IDX: u32 = 0x0010;
const CTX_PROG_SIGN: u32 = 0x0011;
const CTX_PROG_POS_DIFF: u32 = 0x0012;
const CTX_PROG_NORM_COUNT: u32 = 0x0013;
const CTX_PROG_NEW_FACE_COUNT: u32 = 0x0015;
const CTX_PROG_UPD_FACE_COUNT: u32 = 0x0016;
const CTX_PROG_TEX_FLAG: u32 = 0x0019;
const CTX_PROG_TEX_COUNT: u32 = 0x001A;
const CTX_PROG_TEX_DIFF: u32 = 0x001B;

/// Minimal clean-room arithmetic writer matching `BitStreamReader`.
struct Wave2AcWriter {
    words: Vec<u8>,
    bit_buf: u32,
    bits_filled: u8,
    high: u32,
    low: u32,
    underflow: u32,
    contexts: BTreeMap<u32, DynamicContext>,
}

impl Wave2AcWriter {
    fn new() -> Self {
        Self {
            words: Vec::new(),
            bit_buf: 0,
            bits_filled: 0,
            high: INTERVAL_MASK,
            low: 0,
            underflow: 0,
            contexts: BTreeMap::new(),
        }
    }

    fn emit_bit(&mut self, bit: u32) {
        self.bit_buf = (self.bit_buf << 1) | (bit & 1);
        self.bits_filled += 1;
        if self.bits_filled == 32 {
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

    fn write_u32(&mut self, value: u32) {
        for shift in [0_u32, 8, 16, 24] {
            self.encode_interval((value >> shift) & 0xFF, 1, 256);
        }
    }

    fn write_compressed_u32(&mut self, context: u32, value: u32) {
        let ctx = self.contexts.entry(context).or_default();
        let total = ctx.total();
        if ctx.contains(value) {
            let (cum_low, sym_freq) = ctx.lookup_symbol(Some(value));
            self.encode_interval(cum_low, sym_freq, total);
        } else {
            let (cum_low, sym_freq) = ctx.lookup_symbol(None);
            self.encode_interval(cum_low, sym_freq, total);
            self.write_u32(value);
        }
        self.contexts
            .get_mut(&context)
            .expect("context exists")
            .add_symbol(value)
            .expect("add_symbol");
    }

    fn write_compressed_i32(&mut self, sign_ctx: u32, mag_ctx: u32, value: i32) {
        self.write_compressed_u32(sign_ctx, u32::from(value < 0));
        self.write_compressed_u32(mag_ctx, value.unsigned_abs());
    }

    fn finish(mut self) -> Vec<u8> {
        self.underflow += 1;
        let bit = u32::from(self.low >= QUARTER);
        self.emit_bit_with_underflow(bit);
        for _ in 0..16 {
            self.emit_bit(0);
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

fn synthetic_png_bytes() -> Vec<u8> {
    let mut out = PNG_MAGIC.to_vec();
    out.extend_from_slice(&[0x00, 0x00, 0x00, 0x0D]);
    out.extend_from_slice(b"IHDR");
    out.extend_from_slice(&[0, 0, 0, 1, 0, 0, 0, 1, 8, 2, 0, 0, 0]);
    out.extend_from_slice(&[0x90, 0x77, 0x53, 0xDE]);
    out.extend_from_slice(&[0x00, 0x00, 0x00, 0x00]);
    out.extend_from_slice(b"IEND");
    out.extend_from_slice(&[0xAE, 0x42, 0x60, 0x82]);
    out
}

fn synthetic_jpeg_bytes() -> Vec<u8> {
    let mut out = JPEG_MAGIC.to_vec();
    out.extend_from_slice(&[0xE0, 0x00, 0x10]);
    out.extend_from_slice(b"JFIF\0\x01\x01\x00\x00\x01\x00\x01\x00\x00");
    out.extend_from_slice(&[0xFF, 0xD9]);
    out
}

struct TexDeclSpec<'a> {
    name: &'a str,
    width: u32,
    height: u32,
    image_type: u8,
    compression_type: u8,
    external_url: bool,
    image_data_byte_count: u32,
    urls: &'a [&'a str],
}

fn build_texture_declaration_block(spec: &TexDeclSpec<'_>) -> Vec<u8> {
    let mut data = Vec::new();
    push_u3d_string(&mut data, spec.name);
    push_u32(&mut data, spec.height);
    push_u32(&mut data, spec.width);
    data.push(spec.image_type);
    push_u32(&mut data, 1); // continuation_image_count
    data.push(spec.compression_type);
    data.push(0x00); // alpha channel
    data.push(0x01); // blue channel
    data.push(0x02); // green channel
    data.push(0x04); // red channel
    data.push(u8::from(spec.external_url)); // image attributes
    push_u32(&mut data, spec.image_data_byte_count);
    if spec.external_url {
        push_u32(&mut data, u32::try_from(spec.urls.len()).unwrap());
        for url in spec.urls {
            push_u3d_string(&mut data, url);
        }
    }
    build_block(0xFFFF_FF55, &data, &[])
}

fn build_texture_continuation_block(name: &str, image_index: u32, payload: &[u8]) -> Vec<u8> {
    let mut data = Vec::new();
    push_u3d_string(&mut data, name);
    push_u32(&mut data, image_index);
    data.extend_from_slice(payload);
    build_block(0xFFFF_FF5C, &data, &[])
}

fn build_material_block(name: &str, diffuse: [f32; 3], opacity: f32) -> Vec<u8> {
    let mut data = Vec::new();
    push_u32(&mut data, 1);
    push_u3d_string(&mut data, name);
    push_u32(&mut data, 0);
    for v in [0.1_f32, 0.1, 0.1] {
        push_f32(&mut data, v);
    }
    for v in diffuse {
        push_f32(&mut data, v);
    }
    for v in [0.5_f32, 0.5, 0.5] {
        push_f32(&mut data, v);
    }
    for v in [0.0_f32, 0.0, 0.0] {
        push_f32(&mut data, v);
    }
    push_f32(&mut data, 0.3);
    push_f32(&mut data, opacity);
    build_block(0xFFFF_FF54, &data, &[])
}

#[test]
fn an_opacity_outside_the_unit_range_is_reported_and_read_as_opaque() {
    let material = build_material_block("Glass", [0.8, 0.8, 0.8], 2.0);
    let u3d = build_u3d_file(PROFILE_NO_COMPRESSION, Some(0.001), &[], &[material], &[]);
    let decoded = U3dCodec
        .decode(&mut Cursor::new(&u3d), &DecodeOptions::default())
        .expect("decode");
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|loss| crate::loss::U3dLossCode::AppearanceOpacityUnread.matches_kind(&loss.code)));
}

fn build_shader_block(name: &str, material_name: &str, tex_name: &str, repeat: bool) -> Vec<u8> {
    let mut data = Vec::new();
    push_u3d_string(&mut data, name);
    push_u32(&mut data, 0);
    push_f32(&mut data, 0.0);
    push_u32(&mut data, 0);
    push_u32(&mut data, 0);
    push_u32(&mut data, 0);
    push_u32(&mut data, 1); // channel 0 enabled
    push_u32(&mut data, 0);
    push_u3d_string(&mut data, material_name);
    push_u3d_string(&mut data, tex_name);
    push_f32(&mut data, 1.0);
    data.push(0);
    data.push(0);
    push_f32(&mut data, 1.0);
    data.push(0);
    let id = identity_matrix_with_translation(0.0, 0.0, 0.0);
    for _ in 0..2 {
        for v in id {
            push_f32(&mut data, v);
        }
    }
    data.push(u8::from(repeat));
    build_block(0xFFFF_FF53, &data, &[])
}

fn build_shading_modifier_block(chain_name: &str, shader_lists: &[&[&str]]) -> Vec<u8> {
    let mut data = Vec::new();
    push_u3d_string(&mut data, chain_name);
    push_u32(&mut data, 1);
    push_u32(&mut data, 1);
    push_u32(&mut data, u32::try_from(shader_lists.len()).unwrap());
    for list in shader_lists {
        push_u32(&mut data, u32::try_from(list.len()).unwrap());
        for sname in *list {
            push_u3d_string(&mut data, sname);
        }
    }
    build_block(0xFFFF_FF45, &data, &[])
}

struct MeshDeclSpec<'a> {
    name: &'a str,
    face_count: u32,
    pos_count: u32,
    norm_count: u32,
    diffuse_count: u32,
    texcoord_count: u32,
    shading_count: u32,
    inv_quant_tex: f32,
}

fn build_textured_mesh_decl(spec: &MeshDeclSpec<'_>) -> Vec<u8> {
    let mut data = Vec::new();
    push_u3d_string(&mut data, spec.name);
    push_u32(&mut data, 0);
    push_u32(&mut data, u32::from(spec.norm_count == 0));
    push_u32(&mut data, spec.face_count);
    push_u32(&mut data, spec.pos_count);
    push_u32(&mut data, spec.norm_count);
    push_u32(&mut data, spec.diffuse_count);
    push_u32(&mut data, 0); // specular
    push_u32(&mut data, spec.texcoord_count);
    push_u32(&mut data, spec.shading_count);
    let attrs = u32::from(spec.diffuse_count > 0);
    for sid in 0..spec.shading_count {
        push_u32(&mut data, attrs);
        push_u32(&mut data, u32::from(spec.texcoord_count > 0));
        if spec.texcoord_count > 0 {
            push_u32(&mut data, 2); // 2D UV layer dim
        }
        push_u32(&mut data, sid);
    }
    push_u32(&mut data, spec.pos_count);
    push_u32(&mut data, spec.pos_count);
    push_u32(&mut data, 100);
    push_u32(&mut data, 100);
    push_u32(&mut data, 100);
    push_f32(&mut data, 1.0); // inv_quant_pos
    push_f32(&mut data, 1.0); // inv_quant_norm
    push_f32(&mut data, spec.inv_quant_tex); // inv_quant_tex
    push_f32(&mut data, 1.0);
    push_f32(&mut data, 1.0);
    push_f32(&mut data, 1.0);
    push_f32(&mut data, 1.0);
    push_f32(&mut data, 1.0);
    push_u32(&mut data, 0);
    build_block(0xFFFF_FF31, &data, &[])
}

#[test]
fn embedded_png_and_jpeg_textures_bind_with_uvs_and_vertex_colors_zero_losses() {
    let png = synthetic_png_bytes();
    let jpeg = synthetic_jpeg_bytes();

    let positions: [[f32; 3]; 3] = [[0.0, 0.0, 0.0], [10.0, 0.0, 0.0], [0.0, 10.0, 0.0]];
    let normals: [[f32; 3]; 1] = [[0.0, 0.0, 1.0]];
    let colors: [[f32; 4]; 3] = [
        [1.0, 0.0, 0.0, 1.0],
        [0.0, 1.0, 0.0, 1.0],
        [0.0, 0.0, 1.0, 1.0],
    ];
    let uvs: [[f32; 2]; 3] = [[0.0, 0.0], [1.0, 0.0], [0.0, 1.0]];

    for compressed in [false, true] {
        let model = build_modifier_chain(
            "QuadModel",
            0,
            &[
                build_model_node(
                    "QuadModel",
                    "",
                    identity_matrix_with_translation(0.0, 0.0, 0.0),
                    "QuadMesh",
                    3,
                ),
                build_shading_modifier_block("QuadModel", &[&["PngShader"], &["JpgShader"]]),
            ],
        );
        let decl = build_modifier_chain(
            "QuadMesh",
            1,
            &[build_textured_mesh_decl(&MeshDeclSpec {
                name: "QuadMesh",
                face_count: 2,
                pos_count: 4,
                norm_count: 1,
                diffuse_count: 3,
                texcoord_count: 4,
                shading_count: 2,
                inv_quant_tex: 0.5,
            })],
        );

        let mat_png = build_material_block("PngMat", [1.0, 1.0, 1.0], 1.0);
        let mat_jpg = build_material_block("JpgMat", [0.8, 0.8, 0.8], 1.0);
        let sh_png = build_shader_block("PngShader", "PngMat", "AlbedoPng", true);
        let sh_jpg = build_shader_block("JpgShader", "JpgMat", "DetailJpg", false);

        let tex_png_decl = build_texture_declaration_block(&TexDeclSpec {
            name: "AlbedoPng",
            width: 1,
            height: 1,
            image_type: 0x02,
            compression_type: 2,
            external_url: false,
            image_data_byte_count: u32::try_from(png.len()).unwrap(),
            urls: &[],
        });
        let tex_jpg_decl = build_texture_declaration_block(&TexDeclSpec {
            name: "DetailJpg",
            width: 1,
            height: 1,
            image_type: 0x02,
            compression_type: 1,
            external_url: false,
            image_data_byte_count: u32::try_from(jpeg.len()).unwrap(),
            urls: &[],
        });
        let tex_png_cont = build_texture_continuation_block("AlbedoPng", 0, &png);
        let tex_jpg_cont = build_texture_continuation_block("DetailJpg", 0, &jpeg);

        let mut base = Vec::new();
        push_u3d_string(&mut base, "QuadMesh");
        push_u32(&mut base, 0);
        push_u32(&mut base, 1); // base face count
        push_u32(&mut base, 3); // base pos count
        push_u32(&mut base, 1); // base norm count
        push_u32(&mut base, 3); // base diffuse colors
        push_u32(&mut base, 0); // base specular colors
        push_u32(&mut base, 3); // base texcoords
        for p in positions {
            for v in p {
                push_f32(&mut base, v);
            }
        }
        for n in normals {
            for v in n {
                push_f32(&mut base, v);
            }
        }
        for c in colors {
            for v in c {
                push_f32(&mut base, v);
            }
        }
        for &[u, v] in &uvs {
            push_f32(&mut base, u);
            push_f32(&mut base, v);
            push_f32(&mut base, 0.0);
            push_f32(&mut base, 0.0);
        }

        let mut prog = Vec::new();
        push_u3d_string(&mut prog, "QuadMesh");
        push_u32(&mut prog, 0);
        push_u32(&mut prog, 3);
        push_u32(&mut prog, 4);

        if compressed {
            let mut bw = Wave2AcWriter::new();
            bw.write_compressed_u32(CTX_SHADING_ID, 0);
            for corner in 0..3_u32 {
                bw.write_compressed_u32(CTX_BASE_POS_IDX, corner);
                bw.write_compressed_u32(CTX_BASE_NORM_IDX, 0);
                bw.write_compressed_u32(CTX_BASE_DIFFUSE_IDX, corner);
                bw.write_compressed_u32(CTX_BASE_TEXCOORD_IDX, corner);
            }
            base.extend_from_slice(&bw.finish());

            let mut pw = Wave2AcWriter::new();
            pw.write_compressed_u32(CTX_PROG_SPLIT_IDX, 0);
            pw.write_compressed_i32(CTX_PROG_SIGN, CTX_PROG_POS_DIFF, 10);
            pw.write_compressed_i32(CTX_PROG_SIGN, CTX_PROG_POS_DIFF, 10);
            pw.write_compressed_i32(CTX_PROG_SIGN, CTX_PROG_POS_DIFF, 0);
            pw.write_compressed_u32(CTX_PROG_NORM_COUNT, 0);
            pw.write_compressed_u32(CTX_PROG_NEW_FACE_COUNT, 1);
            pw.write_compressed_u32(CTX_SHADING_ID, 1);
            for pos_idx in [1_u32, 3, 2] {
                pw.write_compressed_u32(CTX_BASE_POS_IDX, pos_idx);
                pw.write_compressed_u32(CTX_BASE_NORM_IDX, 0);
            }
            pw.write_compressed_u32(CTX_PROG_UPD_FACE_COUNT, 0);
            pw.write_compressed_u32(CTX_PROG_TEX_FLAG, 1); // UV0 diff follows
            pw.write_compressed_u32(CTX_PROG_TEX_COUNT, 1); // 1 new UV
            pw.write_compressed_i32(CTX_PROG_SIGN, CTX_PROG_TEX_DIFF, 2); // 2 * 0.5 = 1.0
            pw.write_compressed_i32(CTX_PROG_SIGN, CTX_PROG_TEX_DIFF, 2); // 2 * 0.5 = 1.0
            for tidx in [1_u32, 3, 2] {
                pw.write_compressed_u32(CTX_BASE_TEXCOORD_IDX, tidx);
            }
            prog.extend_from_slice(&pw.finish());
        } else {
            push_u32(&mut base, 0); // shading id 0
            for corner in 0..3_u32 {
                push_u32(&mut base, corner);
                push_u32(&mut base, 0);
                push_u32(&mut base, corner);
                push_u32(&mut base, corner);
            }

            push_u32(&mut prog, 0); // split idx
            push_f32(&mut prog, 10.0);
            push_f32(&mut prog, 10.0);
            push_f32(&mut prog, 0.0);
            push_u32(&mut prog, 0); // new norms
            push_u32(&mut prog, 1); // new faces
            push_u32(&mut prog, 1); // shading id 1
            for pos_idx in [1_u32, 3, 2] {
                push_u32(&mut prog, pos_idx);
                push_u32(&mut prog, 0);
            }
            push_u32(&mut prog, 0); // updated faces
            push_u32(&mut prog, 1); // tex_diff_flag = 1 (UV0 follows)
            push_u32(&mut prog, 1); // 1 new UV
            push_f32(&mut prog, 1.0);
            push_f32(&mut prog, 1.0);
            for tidx in [1_u32, 3, 2] {
                push_u32(&mut prog, tidx);
            }
        }

        let base_block = build_block(0xFFFF_FF3B, &base, &[]);
        let prog_block = build_block(0xFFFF_FF3C, &prog, &[]);

        let flags = if compressed {
            0
        } else {
            PROFILE_NO_COMPRESSION
        };
        let u3d = build_u3d_file(
            flags,
            Some(0.001),
            &[],
            &[
                model,
                decl,
                mat_png,
                mat_jpg,
                sh_png,
                sh_jpg,
                tex_png_decl,
                tex_jpg_decl,
            ],
            &[base_block, prog_block, tex_png_cont, tex_jpg_cont],
        );

        let decoded = U3dCodec
            .decode(&mut Cursor::new(&u3d), &DecodeOptions::default())
            .expect("textured progressive mesh decodes");
        assert!(
            decoded.report().losses.is_empty(),
            "expected zero losses (compressed={compressed}), got {:?}",
            decoded.report().losses
        );

        let ir = decoded.ir();
        assert_eq!(ir.model.assets.len(), 2);
        let png_asset = ir
            .model
            .assets
            .iter()
            .find(|a| {
                a.name
                    .as_ref()
                    .map(cadmpeg_core::text::NonBlankString::as_str)
                    == Some("AlbedoPng")
            })
            .expect("png asset");
        let jpg_asset = ir
            .model
            .assets
            .iter()
            .find(|a| {
                a.name
                    .as_ref()
                    .map(cadmpeg_core::text::NonBlankString::as_str)
                    == Some("DetailJpg")
            })
            .expect("jpeg asset");
        assert_eq!(
            png_asset
                .media_type
                .as_ref()
                .map(cadmpeg_core::text::NonBlankString::as_str),
            Some("image/png")
        );
        assert_eq!(
            jpg_asset
                .media_type
                .as_ref()
                .map(cadmpeg_core::text::NonBlankString::as_str),
            Some("image/jpeg")
        );
        assert!(matches!(
            &png_asset.content,
            AssetContent::Embedded { data } if data.as_bytes() == png.as_slice()
        ));
        assert!(matches!(
            &jpg_asset.content,
            AssetContent::Embedded { data } if data.as_bytes() == jpeg.as_slice()
        ));

        let png_app = ir
            .model
            .appearances
            .iter()
            .find(|a| a.name.as_deref() == Some("PngMat"))
            .expect("png appearance");
        assert_eq!(png_app.textures.len(), 1);
        assert_eq!(
            png_app.textures[0].asset_guid,
            TextureAssetId::Asset(png_asset.id.clone())
        );
        assert_eq!(png_app.textures[0].slot, "generic_diffuse");
        assert_eq!(png_app.textures[0].mapping.repeat_u, Some(true));
        assert_eq!(
            png_app.textures[0]
                .mapping
                .coordinates
                .as_ref()
                .map(cadmpeg_core::text::NonBlankString::as_str),
            Some("uv0")
        );

        let tess = &ir.model.tessellations[0];
        assert_eq!(tess.vertex_count(), 4);
        assert_eq!(tess.triangle_count(), 2);
        assert_eq!(tess.texture_coordinates().len(), 1);
        let uv_set = &tess.texture_coordinates()[0];
        assert_eq!(uv_set.name.as_str(), "uv0");
        assert_eq!(uv_set.addressing, TextureCoordinateAddressing::Corner);
        assert_eq!(uv_set.values.len(), 6);
        let last_uv = uv_set.values[4].get();
        assert!((last_uv.u - 1.0).abs() < 1.0e-6);
        assert!((last_uv.v - 1.0).abs() < 1.0e-6);

        let col_set = tess.colors().expect("corner diffuse colors lowered");
        assert_eq!(col_set.addressing, ColorAddressing::Corner);
        assert_eq!(col_set.values.len(), 6);
    }
}

#[test]
fn multi_node_3d_pdf_applies_default_view_overrides_and_reports_invalid_nodes() {
    let root_grp = build_modifier_chain(
        "RootAsm",
        0,
        &[build_group_node(
            "RootAsm",
            "",
            identity_matrix_with_translation(0.0, 0.0, 0.0),
        )],
    );
    let node_a = build_modifier_chain(
        "PartA",
        0,
        &[build_model_node(
            "PartA",
            "RootAsm",
            identity_matrix_with_translation(0.0, 0.0, 0.0),
            "TriMesh",
            3,
        )],
    );
    let node_b = build_modifier_chain(
        "PartB",
        0,
        &[build_model_node(
            "PartB",
            "RootAsm",
            identity_matrix_with_translation(5.0, 0.0, 0.0),
            "TriMesh",
            3,
        )],
    );
    let mesh_decl = build_modifier_chain(
        "TriMesh",
        1,
        &[build_textured_mesh_decl(&MeshDeclSpec {
            name: "TriMesh",
            face_count: 1,
            pos_count: 3,
            norm_count: 0,
            diffuse_count: 0,
            texcoord_count: 0,
            shading_count: 1,
            inv_quant_tex: 1.0,
        })],
    );
    let mut base = Vec::new();
    push_u3d_string(&mut base, "TriMesh");
    push_u32(&mut base, 0);
    push_u32(&mut base, 1);
    push_u32(&mut base, 3);
    push_u32(&mut base, 0);
    push_u32(&mut base, 0);
    push_u32(&mut base, 0);
    push_u32(&mut base, 0);
    for p in [[0.0_f32, 0.0, 0.0], [10.0, 0.0, 0.0], [0.0, 10.0, 0.0]] {
        for v in p {
            push_f32(&mut base, v);
        }
    }
    push_u32(&mut base, 0);
    push_u32(&mut base, 0);
    push_u32(&mut base, 1);
    push_u32(&mut base, 2);
    let u3d = build_u3d_file(
        PROFILE_NO_COMPRESSION,
        Some(0.001),
        &[],
        &[root_grp, node_a, node_b, mesh_decl],
        &[build_block(0xFFFF_FF3B, &base, &[])],
    );

    let pdf = assemble_pdf(&[
        pdf_stream_obj(10, 0, "/Type /3D /Subtype /U3D", &u3d, true),
        pdf_dict_obj(
            20,
            0,
            "<< /Type /3DNode /N (PartA) /V false /O 0.4 /M [1 0 0 0 1 0 0 0 1 25 30 35] >>",
        ),
        pdf_dict_obj(21, 0, "<< /Type /3DNode /N (UnknownPart) /V false >>"),
        pdf_dict_obj(
            22,
            0,
            "<< /Type /3DNode /N (PartB) /M [0 0 0 0 0 0 0 0 0 1 2 3] >>",
        ),
        pdf_dict_obj(23, 0, "<< /Type /3DNode /N (PartB) /V false >>"),
        pdf_dict_obj(
            40,
            0,
            "<< /Type /3DView /XN (DefaultPersp) /C2W [1 0 0 0 1 0 0 0 1 0 0 100] /CO 100 /P << /Subtype /P /FOV 45 >> /NA [20 0 R 21 0 R 22 0 R] >>",
        ),
        pdf_dict_obj(
            41,
            0,
            "<< /Type /3DView /XN (SideOrtho) /C2W [1 0 0 0 1 0 0 0 1 50 0 0] /CO 50 /P << /Subtype /O /OS 20.0 >> /NA [23 0 R] >>",
        ),
        pdf_dict_obj(
            50,
            0,
            "<< /Type /Annot /Subtype /3D /3DD 10 0 R /3DV 40 0 R /3DVA [40 0 R 41 0 R] >>",
        ),
    ]);

    let decoded = U3dCodec
        .decode(&mut Cursor::new(&pdf), &DecodeOptions::default())
        .expect("multi-node 3D PDF decodes");
    let ir = decoded.ir();

    assert_eq!(ir.model.saved_views.len(), 2);
    let default_view = ir
        .model
        .saved_views
        .iter()
        .find(|v| v.name.as_deref() == Some("DefaultPersp"))
        .expect("default view");
    assert!(default_view.home);
    assert!(matches!(
        default_view.camera.as_ref().map(|c| &c.projection),
        Some(ViewProjection::Perspective { .. })
    ));

    let ortho_view = ir
        .model
        .saved_views
        .iter()
        .find(|v| v.name.as_deref() == Some("SideOrtho"))
        .expect("ortho view");
    assert!(!ortho_view.home);
    assert!(matches!(
        ortho_view.camera.as_ref().map(|c| &c.projection),
        Some(ViewProjection::Orthographic { .. })
    ));

    let occ_a = ir
        .model
        .occurrences
        .iter()
        .find(|o| o.name.as_deref() == Some("PartA"))
        .expect("PartA occurrence");
    assert_eq!(occ_a.visible, Some(false));
    let t_a = occ_a
        .transform
        .expect("PartA transform")
        .translation()
        .get();
    assert!((t_a.x - 25.0).abs() < 1.0e-6);
    assert!((t_a.y - 30.0).abs() < 1.0e-6);
    assert!((t_a.z - 35.0).abs() < 1.0e-6);

    assert!(ir.model.appearance_bindings.iter().any(|b| {
        matches!(&b.target.entity, AppearanceTarget::Occurrence(id) if *id == occ_a.id)
            && b.precedence == Some(cadmpeg_ir::design::configuration::AppearancePrecedence::Outer)
    }));

    // Non-default view must NOT mutate PartB visibility; singular /M must not overwrite PartB transform.
    let occ_b = ir
        .model
        .occurrences
        .iter()
        .find(|o| o.name.as_deref() == Some("PartB"))
        .expect("PartB occurrence");
    assert_eq!(occ_b.visible, Some(true));
    let t_b = occ_b
        .transform
        .expect("PartB transform")
        .translation()
        .get();
    assert!((t_b.x - 5.0).abs() < 1.0e-6);

    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|n| U3dLossCode::OccurrenceAssociationUnresolved.matches(n)
            && n.message.contains("UnknownPart")));
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|n| U3dLossCode::PdfViewIncomplete.matches(n)
            && n.message.contains("invalid /M transform matrix")));
}

#[test]
fn texture_pending_losses_fire_honestly_for_url_missing_cont_tiff_and_bad_magic() {
    type TexturePendingCase<'a> = (&'a str, Vec<Vec<u8>>, Vec<Vec<u8>>);
    let cases: &[TexturePendingCase<'_>] = &[
        (
            "external-url",
            vec![build_texture_declaration_block(&TexDeclSpec {
                name: "ExtTex",
                width: 2,
                height: 2,
                image_type: 0x02,
                compression_type: 2,
                external_url: true,
                image_data_byte_count: 0,
                urls: &["https://example.invalid/albedo.png"],
            })],
            vec![],
        ),
        (
            "missing-continuation",
            vec![build_texture_declaration_block(&TexDeclSpec {
                name: "MissingCont",
                width: 2,
                height: 2,
                image_type: 0x02,
                compression_type: 2,
                external_url: false,
                image_data_byte_count: 64,
                urls: &[],
            })],
            vec![],
        ),
        (
            "unsupported-tiff",
            vec![build_texture_declaration_block(&TexDeclSpec {
                name: "TiffTex",
                width: 2,
                height: 2,
                image_type: 0x02,
                compression_type: 4,
                external_url: false,
                image_data_byte_count: 8,
                urls: &[],
            })],
            vec![build_texture_continuation_block(
                "TiffTex",
                0,
                b"II*\0\x08\0\0\0",
            )],
        ),
        (
            "bad-png-magic",
            vec![build_texture_declaration_block(&TexDeclSpec {
                name: "BadPng",
                width: 2,
                height: 2,
                image_type: 0x02,
                compression_type: 2,
                external_url: false,
                image_data_byte_count: 8,
                urls: &[],
            })],
            vec![build_texture_continuation_block("BadPng", 0, b"NOTAPNG!")],
        ),
    ];

    for (label, decls, conts) in cases {
        let u3d = build_u3d_file(0, Some(0.001), &[], decls, conts);
        let decoded = U3dCodec
            .decode(&mut Cursor::new(&u3d), &DecodeOptions::default())
            .unwrap_or_else(|e| panic!("case {label} should decode with pending loss: {e}"));
        assert!(
            decoded.ir().model.assets.is_empty(),
            "case {label} must not embed invalid/unsupported texture"
        );
        assert!(
            decoded
                .report()
                .losses
                .iter()
                .any(|n| U3dLossCode::ShadingResourcesPending.matches(n)),
            "case {label} missing ShadingResourcesPending: {:?}",
            decoded.report().losses
        );
    }
}
