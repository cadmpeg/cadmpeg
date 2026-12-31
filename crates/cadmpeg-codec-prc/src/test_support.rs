// SPDX-License-Identifier: Apache-2.0
//! Synthetic ISO 14739-1 PRC and 3D PDF byte builders for unit and integration
//! tests.

use std::io::Write;

use flate2::write::ZlibEncoder;
use flate2::Compression;

/// Encodes `payload` into a deterministic zlib stream.
pub(crate) fn zlib_compress(payload: &[u8]) -> Vec<u8> {
    let mut encoder = ZlibEncoder::new(Vec::new(), Compression::default());
    encoder.write_all(payload).unwrap();
    encoder.finish().unwrap()
}

/// MSB-first ISO 14739-1 bitstream writer for synthetic test fixtures.
pub(crate) struct BitWriter {
    bytes: Vec<u8>,
    current: u8,
    bits_used: u8,
    double_history: Vec<f64>,
}

impl BitWriter {
    pub(crate) const fn new() -> Self {
        Self {
            bytes: Vec::new(),
            current: 0,
            bits_used: 0,
            double_history: Vec::new(),
        }
    }

    pub(crate) fn write_bit(&mut self, bit: bool) {
        self.current = (self.current << 1) | u8::from(bit);
        self.bits_used += 1;
        if self.bits_used == 8 {
            self.bytes.push(self.current);
            self.current = 0;
            self.bits_used = 0;
        }
    }

    pub(crate) fn write_byte(&mut self, byte: u8) {
        for shift in (0..8).rev() {
            self.write_bit(((byte >> shift) & 1) != 0);
        }
    }

    pub(crate) fn write_u32_fixed(&mut self, value: u32, bit_count: u8) {
        for shift in (0..bit_count).rev() {
            self.write_bit(((value >> shift) & 1) != 0);
        }
    }

    pub(crate) fn write_u32(&mut self, mut value: u32) {
        while value != 0 {
            self.write_bit(true);
            let low = u8::try_from(value & 0xff).unwrap();
            self.write_byte(low);
            value >>= 8;
        }
        self.write_bit(false);
    }

    pub(crate) fn write_i32(&mut self, value: i32) {
        if value == 0 {
            self.write_bit(false);
            return;
        }
        let mut raw = u32::from_ne_bytes(value.to_ne_bytes());
        let negative = value < 0;
        loop {
            let low = u8::try_from(raw & 0xff).unwrap();
            self.write_bit(true);
            self.write_byte(low);
            raw >>= 8;
            let sign_bit = (low & 0x80) != 0;
            if negative {
                if raw == 0
                    || (raw == 0x00ff_ffff || raw == 0x0000_ffff || raw == 0x0000_00ff) && sign_bit
                {
                    break;
                }
            } else if raw == 0 && !sign_bit {
                break;
            }
        }
        self.write_bit(false);
    }

    pub(crate) fn write_uuid(&mut self, uuid: [u32; 4]) {
        for w in uuid {
            self.write_u32(w);
        }
    }

    pub(crate) fn write_string(&mut self, text: &str) {
        if text.is_empty() {
            self.write_bit(false);
            return;
        }
        self.write_bit(true);
        self.write_u32(u32::try_from(text.len()).unwrap());
        for &byte in text.as_bytes() {
            self.write_byte(byte);
        }
    }

    pub(crate) fn write_optional_string(&mut self, text: Option<&str>) {
        match text {
            Some(s) => {
                self.write_bit(true);
                self.write_string(s);
            }
            None => self.write_bit(false),
        }
    }

    pub(crate) fn write_optional_u32(&mut self, value: Option<u32>) {
        match value {
            Some(v) => {
                self.write_bit(true);
                self.write_u32(v);
            }
            None => self.write_bit(false),
        }
    }

    pub(crate) fn write_optional_bool(&mut self, value: Option<bool>) {
        match value {
            Some(b) => {
                self.write_bit(true);
                self.write_bit(b);
            }
            None => self.write_bit(false),
        }
    }

    /// Clean-room encoder matching `crate::bitstream::BitReader::read_double`.
    pub(crate) fn write_double(&mut self, value: f64) {
        if value.to_bits() == 0.0_f64.to_bits() {
            self.write_bit(false);
            return;
        }
        if value.to_bits() == 1.0_f64.to_bits() {
            self.write_bit(true);
            self.write_bit(false);
            self.write_bit(false);
            return;
        }
        if value.to_bits() == (-1.0_f64).to_bits() {
            self.write_bit(true);
            self.write_bit(false);
            self.write_bit(true);
            return;
        }
        if let Some(pos) = self
            .double_history
            .iter()
            .position(|v| v.to_bits() == value.to_bits())
        {
            self.write_bit(true);
            self.write_bit(true);
            self.write_u32_fixed(0, 2);
            self.write_u32(u32::try_from(pos).unwrap());
            return;
        }
        let target_bytes = value.to_be_bytes();
        // Check whether byte-difference coding against the last history value saves bytes.
        if let Some(last) = self.double_history.last().copied() {
            let base_bytes = last.to_be_bytes();
            let mut mask = 0_u8;
            let mut diff_count = 0_usize;
            for i in 0..8 {
                if target_bytes[i] != base_bytes[i] {
                    mask |= 1_u8 << i;
                    diff_count += 1;
                }
            }
            if diff_count <= 5 {
                self.write_bit(true);
                self.write_bit(true);
                self.write_u32_fixed(2, 2);
                self.write_byte(mask);
                for (i, &b) in target_bytes.iter().enumerate() {
                    if (mask & (1_u8 << i)) != 0 {
                        self.write_byte(b);
                    }
                }
                if value.is_finite() {
                    self.double_history.push(value);
                }
                return;
            }
        }
        // Fallback: full 64-bit IEEE-754 big-endian encoding.
        self.write_bit(true);
        self.write_bit(true);
        self.write_u32_fixed(1, 2);
        for b in target_bytes {
            self.write_byte(b);
        }
        if value.is_finite() {
            self.double_history.push(value);
        }
    }

    pub(crate) fn write_double_raw(&mut self, value: f64) {
        self.write_bit(true);
        self.write_bit(true);
        self.write_u32_fixed(1, 2);
        for b in value.to_be_bytes() {
            self.write_byte(b);
        }
        if value.is_finite() {
            self.double_history.push(value);
        }
    }

    pub(crate) fn write_double_diff_from_index(&mut self, base_idx: usize, value: f64) {
        let base_bytes = self.double_history[base_idx].to_be_bytes();
        let target_bytes = value.to_be_bytes();
        let mut mask = 0_u8;
        for i in 0..8 {
            if target_bytes[i] != base_bytes[i] {
                mask |= 1_u8 << i;
            }
        }
        self.write_bit(true);
        self.write_bit(true);
        self.write_u32_fixed(3, 2);
        self.write_u32(u32::try_from(base_idx).unwrap());
        self.write_byte(mask);
        for (i, &b) in target_bytes.iter().enumerate() {
            if (mask & (1_u8 << i)) != 0 {
                self.write_byte(b);
            }
        }
        if value.is_finite() {
            self.double_history.push(value);
        }
    }

    pub(crate) fn write_vec3(&mut self, v: [f64; 3]) {
        for c in v {
            self.write_double(c);
        }
    }

    pub(crate) fn write_schema_entries(&mut self, entries: &[(u32, &[u32])]) {
        self.write_u32(u32::try_from(entries.len()).unwrap());
        for &(entity_type, tokens) in entries {
            self.write_u32(entity_type);
            self.write_u32(u32::try_from(tokens.len()).unwrap());
            for &tok in tokens {
                self.write_u32(tok);
            }
        }
    }

    pub(crate) fn finish(mut self) -> Vec<u8> {
        if self.bits_used > 0 {
            self.current <<= 8 - self.bits_used;
            self.bytes.push(self.current);
        }
        self.bytes
    }
}

/// Builds a synthetic `ModelFileData` uncompressed bitstream carrying
/// `PRC_TYPE_ASM_ModelFile`, an optional internal version attribute, and a
/// model name.
pub(crate) fn build_model_file_bitstream(
    internal_version: Option<i32>,
    model_name: &str,
) -> Vec<u8> {
    let mut writer = BitWriter::new();
    writer.write_u32(0); // schema_entry_count
    writer.write_u32(301); // PRC_TYPE_ASM_ModelFile
    if let Some(version) = internal_version {
        writer.write_u32(1); // attribute count
        writer.write_u32(201); // PRC_TYPE_MISC_Attribute
        writer.write_bit(false); // title is string
        writer.write_string("__PRC_RESERVED_ATTRIBUTE_PRCInternalVersion");
        writer.write_u32(1); // pair count
        writer.write_bit(false); // pair title is string
        writer.write_string("");
        writer.write_u32(1); // integer pair
        writer.write_i32(version);
    } else {
        writer.write_u32(0);
    }
    writer.write_bit(false); // new name (not same_as_current)
    writer.write_string(model_name);
    writer.finish()
}

fn build_section_bitstream(entity_type: u32) -> Vec<u8> {
    let mut writer = BitWriter::new();
    if entity_type == 303 {
        writer.write_u32(0); // schema_entry_count
    }
    writer.write_u32(entity_type);
    writer.finish()
}

/// Builds a minimal valid ISO 14739-1 PRC binary stream with one file
/// structure and all six standard sections plus `ModelFileData`.
pub(crate) fn build_minimal_prc(min_ver: u32, auth_ver: u32, model_name: &str) -> Vec<u8> {
    build_prc_custom(
        min_ver,
        auth_ver,
        &[],
        &zlib_compress(&build_model_file_bitstream(
            i32::try_from(auth_ver).ok(),
            model_name,
        )),
    )
}

/// Builds a PRC stream carrying one top-level uncompressed auxiliary file.
pub(crate) fn build_prc_with_uncompressed_file(aux_payload: &[u8]) -> Vec<u8> {
    build_prc_custom(
        8137,
        8137,
        aux_payload,
        &zlib_compress(&build_model_file_bitstream(Some(8137), "WithAux")),
    )
}

/// Borrowed raw section payloads passed to [`build_prc_with_sections`].
pub(crate) struct PrcSections<'a> {
    pub(crate) globals: &'a [u8],
    pub(crate) tree: &'a [u8],
    pub(crate) tess: &'a [u8],
    pub(crate) geom: &'a [u8],
    pub(crate) extra: &'a [u8],
    pub(crate) model_file: &'a [u8],
}

/// Builds a PRC stream with caller-supplied raw section bytes for all sections.
/// Empty `geom` or `extra` slices produce zero-byte section spans.
pub(crate) fn build_prc_with_sections(
    min_ver: u32,
    auth_ver: u32,
    uncompressed_aux: &[u8],
    sections: &PrcSections<'_>,
) -> Vec<u8> {
    let compress_opt = |raw: &[u8]| {
        if raw.is_empty() {
            Vec::new()
        } else {
            zlib_compress(raw)
        }
    };
    let globals = compress_opt(sections.globals);
    let tree = compress_opt(sections.tree);
    let tess = compress_opt(sections.tess);
    let geom = compress_opt(sections.geom);
    let extra = compress_opt(sections.extra);
    let model_file_bytes = zlib_compress(sections.model_file);
    build_prc_raw_compressed(
        min_ver,
        auth_ver,
        uncompressed_aux,
        &PrcSections {
            globals: &globals,
            tree: &tree,
            tess: &tess,
            geom: &geom,
            extra: &extra,
            model_file: &model_file_bytes,
        },
    )
}

/// Builds a PRC stream with caller-supplied raw `ModelFileData` section bytes
/// (allowing corrupted zlib or corrupted bitstream tests).
pub(crate) fn build_prc_custom(
    min_ver: u32,
    auth_ver: u32,
    uncompressed_aux: &[u8],
    model_file_bytes: &[u8],
) -> Vec<u8> {
    let globals = zlib_compress(&build_section_bitstream(303));
    let tree = zlib_compress(&build_section_bitstream(304));
    let tess = zlib_compress(&build_section_bitstream(305));
    let geom = zlib_compress(&build_section_bitstream(306));
    let extra = zlib_compress(&build_section_bitstream(307));
    build_prc_raw_compressed(
        min_ver,
        auth_ver,
        uncompressed_aux,
        &PrcSections {
            globals: &globals,
            tree: &tree,
            tess: &tess,
            geom: &geom,
            extra: &extra,
            model_file: model_file_bytes,
        },
    )
}

#[cfg(test)]
fn build_prc_raw_compressed(
    min_ver: u32,
    auth_ver: u32,
    uncompressed_aux: &[u8],
    sections: &PrcSections<'_>,
) -> Vec<u8> {
    let PrcSections {
        globals,
        tree,
        tess,
        geom,
        extra,
        model_file: model_file_bytes,
    } = *sections;
    // FileStructureHeader (section 0): 3 + 4 + 4 + 16 + 16 + 4 = 47 bytes.
    let mut fs_header = Vec::with_capacity(47);
    fs_header.extend_from_slice(b"PRC");
    fs_header.extend_from_slice(&min_ver.to_le_bytes());
    fs_header.extend_from_slice(&auth_ver.to_le_bytes());
    for word in [0x0102_0304_u32, 0x0506_0708, 1, 0xa5a5_5a5a] {
        fs_header.extend_from_slice(&word.to_le_bytes());
    }
    for word in [0_u32; 4] {
        fs_header.extend_from_slice(&word.to_le_bytes());
    }
    fs_header.extend_from_slice(&0_u32.to_le_bytes());

    let aux_header_bytes = if uncompressed_aux.is_empty() {
        0
    } else {
        4 + uncompressed_aux.len()
    };
    // Global header size: 47 + (16 + 4 + 4 + 6*4) + 12 + aux_header_bytes = 107 + aux.
    let header_len = 107 + aux_header_bytes;
    let off0 = header_len;
    let off1 = off0 + fs_header.len();
    let off2 = off1 + globals.len();
    let off3 = off2 + tree.len();
    let off4 = off3 + tess.len();
    let off5 = off4 + geom.len();
    let mf_off = off5 + extra.len();
    let file_size = mf_off + model_file_bytes.len();

    let mut out = Vec::with_capacity(file_size);
    out.extend_from_slice(b"PRC");
    out.extend_from_slice(&min_ver.to_le_bytes());
    out.extend_from_slice(&auth_ver.to_le_bytes());
    for word in [0x0102_0304_u32, 0x0506_0708, 2, 0xa5a5_5a5a] {
        out.extend_from_slice(&word.to_le_bytes());
    }
    for word in [0_u32; 4] {
        out.extend_from_slice(&word.to_le_bytes());
    }
    out.extend_from_slice(&1_u32.to_le_bytes()); // number_of_file_structures
    for word in [0x0102_0304_u32, 0x0506_0708, 1, 0xa5a5_5a5a] {
        out.extend_from_slice(&word.to_le_bytes());
    }
    out.extend_from_slice(&0_u32.to_le_bytes()); // reserved
    out.extend_from_slice(&6_u32.to_le_bytes()); // number_of_offsets
    for offset in [off0, off1, off2, off3, off4, off5] {
        out.extend_from_slice(&u32::try_from(offset).unwrap().to_le_bytes());
    }
    out.extend_from_slice(&u32::try_from(mf_off).unwrap().to_le_bytes());
    out.extend_from_slice(&u32::try_from(file_size).unwrap().to_le_bytes());
    if uncompressed_aux.is_empty() {
        out.extend_from_slice(&0_u32.to_le_bytes());
    } else {
        out.extend_from_slice(&1_u32.to_le_bytes());
        out.extend_from_slice(&u32::try_from(uncompressed_aux.len()).unwrap().to_le_bytes());
        out.extend_from_slice(uncompressed_aux);
    }
    debug_assert_eq!(out.len(), header_len);
    out.extend_from_slice(&fs_header);
    out.extend_from_slice(globals);
    out.extend_from_slice(tree);
    out.extend_from_slice(tess);
    out.extend_from_slice(geom);
    out.extend_from_slice(extra);
    out.extend_from_slice(model_file_bytes);
    debug_assert_eq!(out.len(), file_size);
    out
}

/// Builds a synthetic 3D PDF carrying a standard `/Type /3D /Subtype /PRC`
/// stream object (either raw or `FlateDecode`-compressed).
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

/// Builds a synthetic 3D PDF carrying a `FlateDecode`-compressed PRC payload
/// attached as an embedded file (`RichMedia` / `Filespec` style).
pub(crate) fn build_3d_pdf_embedded_file(prc_bytes: &[u8]) -> Vec<u8> {
    let body = zlib_compress(prc_bytes);
    let mut pdf = Vec::new();
    pdf.extend_from_slice(b"%PDF-1.5\n%\xe2\xe3\xcf\xd3\n");
    pdf.extend_from_slice(
        format!(
            "8 0 obj\n<< /Filter /FlateDecode /Length {} >>\nstream\n",
            body.len()
        )
        .as_bytes(),
    );
    pdf.extend_from_slice(&body);
    pdf.extend_from_slice(b"\nendstream\nendobj\n");
    pdf.extend_from_slice(
        b"9 0 obj\n<< /Type /Filespec /EF << /F 8 0 R >> /F (model.prc) >>\nendobj\n%%EOF\n",
    );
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

/// Builds a 3D PDF containing only a `/Subtype /U3D` stream and no PRC data.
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

/// Joins PDF indirect object strings with a standard header and EOF marker.
pub(crate) fn assemble_pdf(objects: &[Vec<u8>]) -> Vec<u8> {
    let mut pdf = Vec::new();
    pdf.extend_from_slice(b"%PDF-1.7\n%\xe2\xe3\xcf\xd3\n");
    for obj in objects {
        pdf.extend_from_slice(obj);
        if !obj.ends_with(b"\n") {
            pdf.push(b'\n');
        }
    }
    pdf.extend_from_slice(b"%%EOF\n");
    pdf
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

/// Builds a synthetic ECMA-363-like U3D header prefix for mixed-payload tests.
pub(crate) fn build_minimal_u3d_payload() -> Vec<u8> {
    let mut out = Vec::with_capacity(36);
    out.extend_from_slice(b"U3D\0");
    out.extend_from_slice(&24_u32.to_le_bytes()); // data_size
    out.extend_from_slice(&0_u32.to_le_bytes()); // meta_size
    out.extend_from_slice(&0_i16.to_le_bytes()); // major
    out.extend_from_slice(&0_i16.to_le_bytes()); // minor
    out.extend_from_slice(&0_u32.to_le_bytes()); // profile
    out.extend_from_slice(&36_u32.to_le_bytes()); // decl_size
    out.extend_from_slice(&36_u64.to_le_bytes()); // file_size
    out.extend_from_slice(&106_u32.to_le_bytes()); // UTF-8
    out
}

/// Builds a two-occurrence review PDF object list with identical view display
/// names, distinct clipping planes, opposite visibility sets, and a graphic
/// callout on the first copy.
pub(crate) fn build_two_occurrence_review_objects(prc_bytes: &[u8]) -> Vec<Vec<u8>> {
    vec![
        pdf_dict_obj(1, 0, "<< /Type /Catalog /Pages 2 0 R >>"),
        pdf_stream_obj(10, 0, "/Type /3D /Subtype /PRC", prc_bytes, true),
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
            "<< /Type /3DView /XN (ReviewView) /IN (ReviewView) /C2W [1 0 0 0 1 0 0 0 1 20 0 100] /CO 100 /P << /Subtype /P /FOV 0.7853981633974483 >> /NA [20 0 R 21 0 R] /SA [30 0 R] >>",
        ),
        pdf_dict_obj(
            41,
            0,
            "<< /Type /3DView /XN (ReviewView) /IN (ReviewView) /C2W [1 0 0 0 1 0 0 0 1 80 0 100] /CO 100 /P << /Subtype /P /FOV 0.7853981633974483 >> /NA [22 0 R 23 0 R] /SA [31 0 R] >>",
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
