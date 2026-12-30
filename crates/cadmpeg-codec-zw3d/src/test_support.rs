// SPDX-License-Identifier: Apache-2.0
//! Synthetic ZW3D and legacy VX container builders for unit and integration tests.

use crate::container::{
    LINE2_NL, LINE2_TAG, LINE2_VAR_END, LINE3_NL, LINE3_START, LINE3_VAR_END, LINE4_NL,
    LINE4_START, LINE4_VAR_END, LINE5_NL, LINE5_START, LINE_LEN, PREAMBLE_LEN,
};

pub(crate) fn build_768_container(
    magic: [u8; 2],
    line2: &[u8],
    line3: &[u8],
    line4: &[u8],
    body: &[u8],
) -> Vec<u8> {
    let mut out = vec![b'*'; PREAMBLE_LEN];
    out[0..2].copy_from_slice(&magic);
    out[LINE_LEN - 1] = b'\n';

    out[LINE_LEN..LINE_LEN + 2].copy_from_slice(LINE2_TAG);
    let n2 = line2.len().min(LINE2_VAR_END - (LINE_LEN + 2));
    out[LINE_LEN + 2..LINE_LEN + 2 + n2].copy_from_slice(&line2[..n2]);
    out[LINE2_NL] = b'\n';

    let n3 = line3.len().min(LINE3_VAR_END - LINE3_START);
    out[LINE3_START..LINE3_START + n3].copy_from_slice(&line3[..n3]);
    out[LINE3_NL] = b'\n';

    let n4 = line4.len().min(LINE4_VAR_END - LINE4_START);
    out[LINE4_START..LINE4_START + n4].copy_from_slice(&line4[..n4]);
    out[LINE4_NL] = b'\n';

    debug_assert_eq!(LINE5_START, 0x200);
    out[LINE5_NL] = b'\n';

    out.extend_from_slice(body);
    out
}

pub(crate) fn build_minimal_png(width: u32, height: u32) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(b"\x89PNG\r\n\x1a\n");
    out.extend_from_slice(&13_u32.to_be_bytes());
    out.extend_from_slice(b"IHDR");
    out.extend_from_slice(&width.to_be_bytes());
    out.extend_from_slice(&height.to_be_bytes());
    out.extend_from_slice(&[8, 2, 0, 0, 0]);
    out.extend_from_slice(&0_u32.to_be_bytes());
    out.extend_from_slice(&0_u32.to_be_bytes());
    out.extend_from_slice(b"IEND");
    out.extend_from_slice(&0_u32.to_be_bytes());
    out
}

pub(crate) fn build_minimal_bmp(width: u32, height: u32) -> Vec<u8> {
    let pixel_bytes = 4_u32;
    let data_offset = 54_u32;
    let file_size = data_offset + pixel_bytes;
    let mut out = vec![0_u8; usize::try_from(file_size).unwrap()];
    out[0..2].copy_from_slice(b"BM");
    out[2..6].copy_from_slice(&file_size.to_le_bytes());
    out[10..14].copy_from_slice(&data_offset.to_le_bytes());
    out[14..18].copy_from_slice(&40_u32.to_le_bytes());
    out[18..22].copy_from_slice(&width.to_le_bytes());
    out[22..26].copy_from_slice(&height.to_le_bytes());
    out[26..28].copy_from_slice(&1_u16.to_le_bytes());
    out[28..30].copy_from_slice(&24_u16.to_le_bytes());
    out
}
