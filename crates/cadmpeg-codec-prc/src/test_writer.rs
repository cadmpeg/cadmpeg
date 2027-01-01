// SPDX-License-Identifier: Apache-2.0
//! Real ISO 14739-1 bitstream and container writer for unit and integration
//! tests. Uses the genuine varint, string, prefix-coded double, schema, and
//! zlib-section encodings.

use std::io::Write;

use flate2::write::ZlibEncoder;
use flate2::Compression;

use crate::bits::double::encode_lookup;
use crate::model::common::prc_type;

/// MSB-first bit writer producing ISO 14739-1 section payloads.
#[derive(Default)]
pub(crate) struct BitWriter {
    bytes: Vec<u8>,
    bit_pos: usize,
}

impl BitWriter {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    pub(crate) fn bit_len(&self) -> usize {
        self.bit_pos
    }

    pub(crate) fn write_bool(&mut self, value: bool) {
        let byte_idx = self.bit_pos >> 3;
        let bit_off = self.bit_pos & 7;
        if byte_idx >= self.bytes.len() {
            self.bytes.push(0);
        }
        if value {
            self.bytes[byte_idx] |= 0x80 >> bit_off;
        }
        self.bit_pos += 1;
    }

    pub(crate) fn write_bits(&mut self, value: u32, count: u32) {
        for i in (0..count).rev() {
            self.write_bool(((value >> i) & 1) != 0);
        }
    }

    pub(crate) fn write_u8(&mut self, value: u8) {
        self.write_bits(u32::from(value), 8);
    }

    pub(crate) fn write_i8(&mut self, value: i8) {
        self.write_u8(u8::from_ne_bytes(value.to_ne_bytes()));
    }

    pub(crate) fn write_u16_le(&mut self, value: u16) {
        for b in value.to_le_bytes() {
            self.write_u8(b);
        }
    }

    pub(crate) fn write_u32_le(&mut self, value: u32) {
        for b in value.to_le_bytes() {
            self.write_u8(b);
        }
    }

    pub(crate) fn write_f32_le(&mut self, value: f32) {
        for b in value.to_le_bytes() {
            self.write_u8(b);
        }
    }

    pub(crate) fn write_u32(&mut self, mut value: u32) {
        while value != 0 {
            self.write_bool(true);
            self.write_u8(u8::try_from(value & 0xFF).unwrap_or(0));
            value >>= 8;
        }
        self.write_bool(false);
    }

    pub(crate) fn write_i32(&mut self, mut value: i32) {
        let mut last: u8 = 0;
        loop {
            let done_pos = value == 0 && (last & 0x80) == 0;
            let done_neg = value == -1 && (last & 0x80) != 0;
            if done_pos || done_neg {
                break;
            }
            self.write_bool(true);
            last = u8::try_from(value & 0xFF).unwrap_or(0);
            self.write_u8(last);
            value >>= 8;
        }
        self.write_bool(false);
    }

    pub(crate) fn write_double(&mut self, value: f64) {
        let (is_exp, bit_len, code, negative) =
            encode_lookup(value).expect("finite double in PRC table");
        self.write_bits(code, bit_len);
        let bits = value.to_bits();
        if bits << 1 == 0 {
            return;
        }
        self.write_bool(negative);
        if !is_exp {
            return;
        }
        let mantissa = bits & 0x000F_FFFF_FFFF_FFFF;
        if mantissa == 0 {
            self.write_bool(false);
            return;
        }
        self.write_bool(true);
        let le = bits.to_le_bytes();
        self.write_bits(u32::from(le[6] & 0x0F), 4);
        for idx in (0..=5).rev() {
            self.write_bool(true);
            self.write_u8(le[idx]);
        }
    }

    pub(crate) fn write_vec2(&mut self, v: [f64; 2]) {
        self.write_double(v[0]);
        self.write_double(v[1]);
    }

    pub(crate) fn write_vec3(&mut self, v: [f64; 3]) {
        self.write_double(v[0]);
        self.write_double(v[1]);
        self.write_double(v[2]);
    }

    pub(crate) fn write_string(&mut self, s: &str) {
        if s.is_empty() {
            self.write_bool(false);
            return;
        }
        self.write_bool(true);
        let raw = s.as_bytes();
        self.write_u32(u32::try_from(raw.len()).expect("string len fits u32"));
        for &b in raw {
            self.write_u8(b);
        }
    }

    pub(crate) fn write_user_data(&mut self, bits: &[bool]) {
        self.write_u32(u32::try_from(bits.len()).expect("user data len fits u32"));
        for &b in bits {
            self.write_bool(b);
        }
    }

    pub(crate) fn write_uuid_compressed(&mut self, uuid: [u32; 4]) {
        for word in uuid {
            self.write_u32(word);
        }
    }

    pub(crate) fn write_name(&mut self, name: &str, current: &mut String) {
        if name == current.as_str() {
            self.write_bool(true);
        } else {
            self.write_bool(false);
            self.write_string(name);
            current.clear();
            current.push_str(name);
        }
    }

    pub(crate) fn write_content_prc_base(&mut self, name: &str, current: &mut String) {
        self.write_u32(0); // attribute count
        self.write_name(name, current);
    }

    pub(crate) fn write_content_prc_ref_base(
        &mut self,
        name: &str,
        uid: u32,
        current: &mut String,
    ) {
        self.write_content_prc_base(name, current);
        self.write_u32(0);
        self.write_u32(0);
        self.write_u32(uid);
    }

    pub(crate) fn write_base_with_graphics(
        &mut self,
        name: &str,
        uid: u32,
        biased_layer: u32,
        biased_style: u32,
        behavior: u16,
        current_name: &mut String,
    ) {
        self.write_content_prc_ref_base(name, uid, current_name);
        self.write_bool(false); // same_graphics = false
        self.write_u32(biased_layer);
        self.write_u32(biased_style);
        self.write_u16_le(behavior);
    }

    pub(crate) fn finish(self) -> Vec<u8> {
        self.bytes
    }

    pub(crate) fn finish_zlib(self) -> Vec<u8> {
        zlib_compress(&self.bytes)
    }
}

pub(crate) fn zlib_compress(data: &[u8]) -> Vec<u8> {
    let mut enc = ZlibEncoder::new(Vec::new(), Compression::default());
    enc.write_all(data).expect("zlib write");
    enc.finish().expect("zlib finish")
}

/// Builds a valid minimal PRC stream containing one file structure and real
/// ISO 14739-1 compressed sections (`Globals`, `Tree`, `Tessellation`,
/// `Geometry`, `ExtraGeometry`, `ModelFileData`).
pub(crate) struct PrcFixtureBuilder {
    pub(crate) min_ver: u32,
    pub(crate) auth_ver: u32,
    pub(crate) fs_uuid: [u32; 4],
    pub(crate) app_uuid: [u32; 4],
    pub(crate) header_aux: Vec<Vec<u8>>,
    pub(crate) fs_aux: Vec<Vec<u8>>,
    pub(crate) globals: Vec<u8>,
    pub(crate) tree: Vec<u8>,
    pub(crate) tessellation: Vec<u8>,
    pub(crate) geometry: Vec<u8>,
    pub(crate) extra_geometry: Vec<u8>,
    pub(crate) model_file: Vec<u8>,
}

impl PrcFixtureBuilder {
    pub(crate) fn new(min_ver: u32, auth_ver: u32, model_name: &str) -> Self {
        let fs_uuid = [0x0102_0304, 0x0506_0708, 0x0000_0002, 0xA5A5_5A5A];
        Self {
            min_ver,
            auth_ver,
            fs_uuid,
            app_uuid: [0; 4],
            header_aux: Vec::new(),
            fs_aux: Vec::new(),
            globals: build_empty_globals("Globals"),
            tree: build_empty_tree("Tree"),
            tessellation: build_empty_tessellation("Tess"),
            geometry: Vec::new(),
            extra_geometry: build_empty_extra_geometry("Extra"),
            model_file: build_model_file(model_name, 1.0, fs_uuid, 1, &[]),
        }
    }

    pub(crate) fn build(&self) -> Vec<u8> {
        let mut fs_hdr = Vec::new();
        fs_hdr.extend_from_slice(b"PRC");
        fs_hdr.extend_from_slice(&self.min_ver.to_le_bytes());
        fs_hdr.extend_from_slice(&self.auth_ver.to_le_bytes());
        for w in self.fs_uuid {
            fs_hdr.extend_from_slice(&w.to_le_bytes());
        }
        for w in self.app_uuid {
            fs_hdr.extend_from_slice(&w.to_le_bytes());
        }
        fs_hdr.extend_from_slice(&u32::try_from(self.fs_aux.len()).unwrap().to_le_bytes());
        for blk in &self.fs_aux {
            fs_hdr.extend_from_slice(&u32::try_from(blk.len()).unwrap().to_le_bytes());
            fs_hdr.extend_from_slice(blk);
        }

        let aux_bytes: usize = self.header_aux.iter().map(|b| 4 + b.len()).sum();
        let header_len = 47 + (16 + 4 + 4 + 6 * 4) + 12 + aux_bytes;
        let off_hdr = header_len;
        let off_glob = off_hdr + fs_hdr.len();
        let off_tree = off_glob + self.globals.len();
        let off_tess = off_tree + self.tree.len();
        let off_geom = off_tess + self.tessellation.len();
        let off_extra = off_geom + self.geometry.len();
        let off_mf = off_extra + self.extra_geometry.len();
        let file_size = off_mf + self.model_file.len();

        let mut out = Vec::with_capacity(file_size);
        out.extend_from_slice(b"PRC");
        out.extend_from_slice(&self.min_ver.to_le_bytes());
        out.extend_from_slice(&self.auth_ver.to_le_bytes());
        for w in self.fs_uuid {
            out.extend_from_slice(&w.to_le_bytes());
        }
        for w in self.app_uuid {
            out.extend_from_slice(&w.to_le_bytes());
        }
        out.extend_from_slice(&1u32.to_le_bytes());
        for w in self.fs_uuid {
            out.extend_from_slice(&w.to_le_bytes());
        }
        out.extend_from_slice(&0u32.to_le_bytes()); // reserved
        out.extend_from_slice(&6u32.to_le_bytes()); // 6 sections
        for off in [off_hdr, off_glob, off_tree, off_tess, off_geom, off_extra] {
            out.extend_from_slice(&u32::try_from(off).unwrap().to_le_bytes());
        }
        out.extend_from_slice(&u32::try_from(off_mf).unwrap().to_le_bytes());
        out.extend_from_slice(&u32::try_from(file_size).unwrap().to_le_bytes());
        out.extend_from_slice(&u32::try_from(self.header_aux.len()).unwrap().to_le_bytes());
        for blk in &self.header_aux {
            out.extend_from_slice(&u32::try_from(blk.len()).unwrap().to_le_bytes());
            out.extend_from_slice(blk);
        }
        out.extend_from_slice(&fs_hdr);
        out.extend_from_slice(&self.globals);
        out.extend_from_slice(&self.tree);
        out.extend_from_slice(&self.tessellation);
        out.extend_from_slice(&self.geometry);
        out.extend_from_slice(&self.extra_geometry);
        out.extend_from_slice(&self.model_file);
        debug_assert_eq!(out.len(), file_size);
        out
    }
}

pub(crate) fn build_empty_globals(name: &str) -> Vec<u8> {
    let mut w = BitWriter::new();
    let mut cur = String::new();
    w.write_u32(0); // schema count
    w.write_u32(prc_type::ASM_FILE_STRUCTURE_GLOBALS);
    w.write_content_prc_base(name, &mut cur);
    w.write_u32(0); // referenced file structures
    w.write_double(0.001); // tess chord
    w.write_double(40.0); // tess angle
    w.write_string(""); // default font
    w.write_u32(0); // font keys
    w.write_u32(0); // colors
    w.write_u32(0); // pictures
    w.write_u32(0); // textures
    w.write_u32(0); // materials
    w.write_u32(0); // line patterns
    w.write_u32(0); // styles
    w.write_u32(0); // fill patterns
    w.write_u32(0); // ref coord systems
    w.write_user_data(&[]);
    w.finish_zlib()
}

pub(crate) fn build_empty_tree(name: &str) -> Vec<u8> {
    let mut w = BitWriter::new();
    let mut cur = String::new();
    w.write_u32(prc_type::ASM_FILE_STRUCTURE_TREE);
    w.write_content_prc_base(name, &mut cur);
    w.write_u32(0); // parts
    w.write_u32(0); // products
    w.write_u32(prc_type::ASM_FILE_STRUCTURE);
    w.write_content_prc_base(name, &mut cur);
    w.write_u32(1); // next available index
    w.write_u32(0); // root product occurrence index
    w.write_user_data(&[]);
    w.finish_zlib()
}

pub(crate) fn build_empty_tessellation(name: &str) -> Vec<u8> {
    let mut w = BitWriter::new();
    let mut cur = String::new();
    w.write_u32(prc_type::ASM_FILE_STRUCTURE_TESSELLATION);
    w.write_content_prc_base(name, &mut cur);
    w.write_u32(0);
    w.write_user_data(&[]);
    w.finish_zlib()
}

pub(crate) fn build_empty_extra_geometry(name: &str) -> Vec<u8> {
    let mut w = BitWriter::new();
    let mut cur = String::new();
    w.write_u32(prc_type::ASM_FILE_STRUCTURE_EXTRA_GEOMETRY);
    w.write_content_prc_base(name, &mut cur);
    w.write_u32(0);
    w.write_user_data(&[]);
    w.finish_zlib()
}

pub(crate) fn build_model_file(
    name: &str,
    units_in_mm: f64,
    fs_uuid: [u32; 4],
    fs_count: usize,
    roots: &[(u32, bool)],
) -> Vec<u8> {
    let mut w = BitWriter::new();
    let mut cur = String::new();
    w.write_u32(0); // schema count
    w.write_u32(prc_type::ASM_MODEL_FILE);
    w.write_content_prc_base(name, &mut cur);
    w.write_bool(false); // units_from_cad_file
    w.write_double(units_in_mm);
    w.write_u32(u32::try_from(roots.len()).unwrap());
    for &(idx, active) in roots {
        w.write_uuid_compressed(fs_uuid);
        w.write_u32(idx);
        w.write_bool(active);
    }
    for i in 0..fs_count {
        w.write_u32(u32::try_from(i).unwrap());
    }
    w.write_user_data(&[]);
    w.finish_zlib()
}

/// Convenience helper returning a minimal valid PRC stream with empty sections.
pub(crate) fn build_minimal_prc(min_ver: u32, auth_ver: u32, model_name: &str) -> Vec<u8> {
    PrcFixtureBuilder::new(min_ver, auth_ver, model_name).build()
}

/// Convenience helper returning a minimal valid PRC stream with one auxiliary
/// uncompressed file block in the global header.
pub(crate) fn build_prc_with_uncompressed_file(payload: &[u8]) -> Vec<u8> {
    let mut b = PrcFixtureBuilder::new(8137, 8137, "WithAux");
    b.header_aux.push(payload.to_vec());
    b.build()
}

/// Builds a synthetic 3D PDF carrying a `/Type /3D /Subtype /PRC` stream.
pub(crate) fn build_3d_pdf_annotation(prc_bytes: &[u8], flate: bool) -> Vec<u8> {
    let body = if flate {
        zlib_compress(prc_bytes)
    } else {
        prc_bytes.to_vec()
    };
    let filter_entry = if flate { "/Filter /FlateDecode " } else { "" };
    let mut pdf = Vec::new();
    pdf.extend_from_slice(b"%PDF-1.7\n%\xe2\xe3\xcf\xd3\n");
    pdf.extend_from_slice(b"1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n");
    pdf.extend_from_slice(
        format!(
            "3 0 obj\n<< /Type /3D /Subtype /PRC /AN << /Subtype /Linear >> {filter_entry}/Length {} >>\nstream\n",
            body.len()
        )
        .as_bytes(),
    );
    pdf.extend_from_slice(&body);
    pdf.extend_from_slice(b"\nendstream\nendobj\n%%EOF\n");
    pdf
}

/// Builds an ordinary 2D PDF without any 3D or PRC stream.
pub(crate) fn build_2d_pdf() -> Vec<u8> {
    let content = zlib_compress(b"BT /F1 12 Tf 72 720 Td (Hello 2D PDF) Tj ET");
    let mut pdf = Vec::new();
    pdf.extend_from_slice(b"%PDF-1.7\n");
    pdf.extend_from_slice(b"1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n");
    pdf.extend_from_slice(
        format!(
            "3 0 obj\n<< /Filter /FlateDecode /Length {} >>\nstream\n",
            content.len()
        )
        .as_bytes(),
    );
    pdf.extend_from_slice(&content);
    pdf.extend_from_slice(b"\nendstream\nendobj\n%%EOF\n");
    pdf
}

/// Builds a 3D PDF containing only a `/Subtype /U3D` stream.
pub(crate) fn build_3d_pdf_u3d_only() -> Vec<u8> {
    let u3d = zlib_compress(b"U3D\x00synthetic-u3d-stream-payload");
    let mut pdf = Vec::new();
    pdf.extend_from_slice(b"%PDF-1.7\n");
    pdf.extend_from_slice(
        format!(
            "4 0 obj\n<< /Type /3D /Subtype /U3D /Filter /FlateDecode /Length {} >>\nstream\n",
            u3d.len()
        )
        .as_bytes(),
    );
    pdf.extend_from_slice(&u3d);
    pdf.extend_from_slice(b"\nendstream\nendobj\n%%EOF\n");
    pdf
}
