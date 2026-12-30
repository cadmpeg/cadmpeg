// SPDX-License-Identifier: Apache-2.0
//! Synthetic CATIA V4 `.model` builders for unit and integration tests.

use crate::container::{CATIA_MAGIC, EBCDIC_SPACE, ELEMENT_NAME_MARKER, RECORD_LEN, SENTINEL_WORD};
use crate::ebcdic;

/// Builder for a synthetic 80-byte-framed CATIA V4 `.model` byte stream.
pub(crate) struct ModelBuilder {
    model_name: String,
    header_version: u32,
    model_id: String,
    charset_tag: String,
    platform_code: u32,
    data_records: Vec<Vec<u8>>,
    index_bytes: Vec<u8>,
    data_trailer: Option<[u8; 8]>,
    index_trailer: Option<[u8; 8]>,
    plane_count: u32,
    surface_count: u32,
    face_count: u32,
    volume_count: u32,
    scale_factor: f64,
    sheet_size: Option<(f64, f64)>,
    sentinel_count: usize,
    data_words_override: Option<u32>,
}

impl Default for ModelBuilder {
    fn default() -> Self {
        Self {
            model_name: "SAMPLE-V4".to_owned(),
            header_version: 7,
            model_id: "03.10000.12.3400.00000.00.0000.00000.000".to_owned(),
            charset_tag: "ASCI".to_owned(),
            platform_code: 120,
            data_records: Vec::new(),
            index_bytes: Vec::new(),
            data_trailer: Some(*b"TCX-0001"),
            index_trailer: Some(*b"TCX-0002"),
            plane_count: 0,
            surface_count: 0,
            face_count: 0,
            volume_count: 0,
            scale_factor: 1.0,
            sheet_size: Some((1188.0, 840.0)),
            sentinel_count: 2,
            data_words_override: None,
        }
    }
}

impl ModelBuilder {
    pub(crate) fn with_named_element(mut self, id: u32, name: &str) -> Self {
        let mut rec = vec![0_u8; 32];
        rec[0..4].copy_from_slice(&id.to_be_bytes());
        rec[4..8].copy_from_slice(&4_u32.to_be_bytes());
        rec[16..24].copy_from_slice(&ELEMENT_NAME_MARKER);
        let mut name_buf = [b' '; 8];
        for (dst, src) in name_buf.iter_mut().zip(name.bytes()) {
            *dst = src;
        }
        rec[24..32].copy_from_slice(&name_buf);
        self.data_records.push(rec);
        self
    }

    pub(crate) fn with_basic_record(
        mut self,
        id: u32,
        user: &str,
        timestamp: &str,
        release: &str,
    ) -> Self {
        let mut rec = vec![0_u8; 16 * 8];
        rec[0..4].copy_from_slice(&id.to_be_bytes());
        rec[4..8].copy_from_slice(&16_u32.to_be_bytes());
        rec[16..24].copy_from_slice(&ELEMENT_NAME_MARKER);
        rec[24..32].copy_from_slice(b"*BASIC  ");
        let meta_start = 48usize;
        let mut user_buf = [b' '; 10];
        for (dst, src) in user_buf.iter_mut().zip(user.bytes()) {
            *dst = src;
        }
        let mut ts_buf = [b' '; 14];
        for (dst, src) in ts_buf.iter_mut().zip(timestamp.bytes()) {
            *dst = src;
        }
        let mut rel_buf = [b' '; 48];
        for (dst, src) in rel_buf.iter_mut().zip(release.bytes()) {
            *dst = src;
        }
        rec[meta_start..meta_start + 10].copy_from_slice(&user_buf);
        rec[meta_start + 10..meta_start + 24].copy_from_slice(&ts_buf);
        rec[meta_start + 24..meta_start + 72].copy_from_slice(&rel_buf);
        self.data_records.push(rec);
        self
    }

    pub(crate) fn with_datamark(mut self, id: u32, tags: &[&str]) -> Self {
        let body = tags.join("  ");
        let raw_len = 24 + body.len();
        let word_len = raw_len.div_ceil(8);
        let mut rec = vec![0_u8; word_len * 8];
        rec[0..4].copy_from_slice(&id.to_be_bytes());
        rec[4..8].copy_from_slice(&u32::try_from(word_len).unwrap_or(0).to_be_bytes());
        rec[16..24].copy_from_slice(b"DATAMARK");
        rec[24..24 + body.len()].copy_from_slice(body.as_bytes());
        self.data_records.push(rec);
        self
    }

    pub(crate) fn with_summary_counts(
        mut self,
        planes: u32,
        surfaces: u32,
        faces: u32,
        volumes: u32,
    ) -> Self {
        self.plane_count = planes;
        self.surface_count = surfaces;
        self.face_count = faces;
        self.volume_count = volumes;
        self
    }

    pub(crate) fn with_index_words(mut self, words: usize) -> Self {
        self.index_bytes = vec![0_u8; words * 8];
        self
    }

    pub(crate) fn with_sentinels(mut self, count: usize) -> Self {
        self.sentinel_count = count;
        self
    }

    pub(crate) fn with_data_words_override(mut self, words: u32) -> Self {
        self.data_words_override = Some(words);
        self
    }

    pub(crate) fn with_raw_data_record(mut self, record: Vec<u8>) -> Self {
        self.data_records.push(record);
        self
    }

    pub(crate) fn build(self) -> Vec<u8> {
        let mut data = Vec::new();
        for rec in &self.data_records {
            data.extend_from_slice(rec);
        }
        if let Some(tag) = self.data_trailer {
            data.extend_from_slice(&tag);
        }

        let mut index = self.index_bytes;
        if let Some(tag) = self.index_trailer {
            index.extend_from_slice(&tag);
        }

        let data_words = self
            .data_words_override
            .unwrap_or_else(|| u32::try_from(data.len() / 8).unwrap_or(0));
        let index_words = u32::try_from(index.len() / 8).unwrap_or(0);

        let control_len = 0x620_usize;
        let mut control = vec![0_u8; control_len];
        control[0x00..0x04].copy_from_slice(&0x620_u32.to_be_bytes());
        control[0x0C..0x10].copy_from_slice(&1_000_000_u32.to_be_bytes());
        control[0x10..0x14].copy_from_slice(&500_000_u32.to_be_bytes());
        control[0x28..0x2C].copy_from_slice(&data_words.to_be_bytes());
        control[0x2C..0x30].copy_from_slice(&index_words.to_be_bytes());
        control[0x50..0x58].copy_from_slice(&self.scale_factor.to_be_bytes());
        control[0x98..0x9C].copy_from_slice(&self.plane_count.to_be_bytes());
        control[0x9C..0xA0].copy_from_slice(&self.surface_count.to_be_bytes());
        control[0xA0..0xA4].copy_from_slice(&self.face_count.to_be_bytes());
        control[0xA4..0xA8].copy_from_slice(&self.volume_count.to_be_bytes());
        if let Some((w, h)) = self.sheet_size {
            control[0x4C8..0x4D0].copy_from_slice(&w.to_be_bytes());
            control[0x4D0..0x4D8].copy_from_slice(&h.to_be_bytes());
        }

        let mut out = Vec::new();
        // Record 0: EBCDIC model name
        let mut rec0 = ebcdic::encode_cp037(&self.model_name);
        rec0.resize(RECORD_LEN, EBCDIC_SPACE);
        out.extend_from_slice(&rec0);

        // Record 1: ASCII "CATIA   " + header version
        let mut rec1 = [0_u8; RECORD_LEN];
        rec1[0..8].copy_from_slice(CATIA_MAGIC);
        rec1[0x20..0x24].copy_from_slice(&self.header_version.to_be_bytes());
        out.extend_from_slice(&rec1);

        // Record 2: EBCDIC model ID + charset tag + platform code
        let mut rec2 = [0_u8; RECORD_LEN];
        let mut id_bytes = ebcdic::encode_cp037(&self.model_id);
        id_bytes.resize(40, EBCDIC_SPACE);
        rec2[0..40].copy_from_slice(&id_bytes);
        let mut cs_bytes = ebcdic::encode_cp037(&self.charset_tag);
        cs_bytes.resize(4, EBCDIC_SPACE);
        rec2[48..52].copy_from_slice(&cs_bytes);
        rec2[52..56].copy_from_slice(&self.platform_code.to_be_bytes());
        out.extend_from_slice(&rec2);

        push_chunk(&mut out, &control);
        push_chunk(&mut out, &data);
        push_chunk(&mut out, &index);

        for _ in 0..self.sentinel_count {
            let mut sent = [EBCDIC_SPACE; RECORD_LEN];
            sent[0..4].copy_from_slice(&SENTINEL_WORD.to_be_bytes());
            out.extend_from_slice(&sent);
        }
        out
    }
}

fn push_chunk(out: &mut Vec<u8>, payload: &[u8]) {
    let mut hdr = [EBCDIC_SPACE; RECORD_LEN];
    hdr[0..4].copy_from_slice(&u32::try_from(payload.len()).unwrap_or(0).to_be_bytes());
    out.extend_from_slice(&hdr);
    out.extend_from_slice(payload);
    let rem = payload.len() % RECORD_LEN;
    if rem != 0 {
        out.resize(out.len() + (RECORD_LEN - rem), EBCDIC_SPACE);
    }
}
