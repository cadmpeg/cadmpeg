// SPDX-License-Identifier: Apache-2.0
//! Synthetic `.plasticity` builders for unit and integration tests.

use crate::container::{HEADER_LEN, KNOWN_CONTAINER_VERSION, MAGIC, TAG_BIN, TAG_JSON, TAG_THMB};

pub(crate) fn build_container(version: u32, chunks: &[(&[u8; 4], &[u8])]) -> Vec<u8> {
    let payload_total: usize = chunks.iter().map(|(_, data)| 8 + data.len()).sum();
    let total = HEADER_LEN + payload_total;
    let mut out = Vec::with_capacity(total);
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&version.to_le_bytes());
    out.extend_from_slice(
        &u32::try_from(total)
            .expect("synthetic file fits u32")
            .to_le_bytes(),
    );
    for (tag, data) in chunks {
        out.extend_from_slice(
            &u32::try_from(data.len())
                .expect("synthetic chunk fits u32")
                .to_le_bytes(),
        );
        out.extend_from_slice(*tag);
        out.extend_from_slice(data);
    }
    out
}

pub(crate) fn minimal_png(width: u32, height: u32) -> Vec<u8> {
    let mut out = Vec::with_capacity(33);
    out.extend_from_slice(b"\x89PNG\r\n\x1a\n");
    out.extend_from_slice(&13_u32.to_be_bytes());
    out.extend_from_slice(b"IHDR");
    out.extend_from_slice(&width.to_be_bytes());
    out.extend_from_slice(&height.to_be_bytes());
    out.extend_from_slice(&[8, 6, 0, 0, 0]);
    out.extend_from_slice(&[0, 0, 0, 0]);
    out
}

pub(crate) fn minimal_document(
    manifest_json: &str,
    bin: Option<&[u8]>,
    thmb: Option<&[u8]>,
) -> Vec<u8> {
    let mut chunks: Vec<(&[u8; 4], &[u8])> = vec![(TAG_JSON, manifest_json.as_bytes())];
    if let Some(b) = bin {
        chunks.push((TAG_BIN, b));
    }
    if let Some(t) = thmb {
        chunks.push((TAG_THMB, t));
    }
    build_container(KNOWN_CONTAINER_VERSION, &chunks)
}
