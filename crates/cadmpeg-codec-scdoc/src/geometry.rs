// SPDX-License-Identifier: Apache-2.0
//! Bounded header probes for embedded geometry streams, tessellation facets,
//! and preview thumbnails inside `SpaceClaim` / Discovery OPC packages.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

const ACIS_BINARY_MAGIC: &[u8] = b"ACIS BinaryFile";
const PARASOLID_TRANSMIT_MARKER: &[u8] = b": TRANSMIT FILE created by modeller version ";
const PARASOLID_B3_PREFIX: &[u8] = b"B3\x00\x00\x00";
const FACETS_MAGIC: &[u8] = b"facets  ";
use cadmpeg_ir::assets::PNG_MAGIC;

// resource-cap: MAX_STREAM_PROBE_BYTES = 1
pub(crate) const MAX_STREAM_PROBE_BYTES: usize = 256;

/// Summary of an embedded ACIS `.sab` stream header.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct AcisHeaderProbe {
    pub(crate) valid_magic: bool,
}

/// Summary of an embedded Parasolid `.x_b` transmit stream header.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct ParasolidHeaderProbe {
    pub(crate) valid_magic: bool,
    pub(crate) framed_b3: bool,
    pub(crate) modeller_version: Option<String>,
    pub(crate) schema_token: Option<String>,
}

/// Probes the leading bytes of an embedded `SpaceClaim/Geometry/*.sab` stream.
pub(crate) fn probe_acis_sab(head: &[u8]) -> AcisHeaderProbe {
    AcisHeaderProbe {
        valid_magic: head.starts_with(ACIS_BINARY_MAGIC),
    }
}

/// Probes the leading bytes of an embedded `SpaceClaim/Geometry/*.x_b` stream.
pub(crate) fn probe_parasolid_xb(head: &[u8]) -> ParasolidHeaderProbe {
    let framed_b3 = head.starts_with(PARASOLID_B3_PREFIX);
    let body = if framed_b3 {
        &head[PARASOLID_B3_PREFIX.len()..]
    } else {
        head
    };
    let valid_magic = body.starts_with(PARASOLID_TRANSMIT_MARKER);
    let modeller_version = valid_magic
        .then(|| {
            let rest = &body[PARASOLID_TRANSMIT_MARKER.len()..];
            let end = rest.iter().take_while(|byte| byte.is_ascii_digit()).count();
            String::from_utf8_lossy(&rest[..end]).into_owned()
        })
        .filter(|s| !s.is_empty());
    let schema_token = find_schema_token(head);
    ParasolidHeaderProbe {
        valid_magic,
        framed_b3,
        modeller_version,
        schema_token,
    }
}

/// Checks whether `SpaceClaim/Graphics/facets.bin` starts with the `facets  `
/// signature.
pub(crate) fn has_facets_magic(head: &[u8]) -> bool {
    head.starts_with(FACETS_MAGIC)
}

/// Checks whether a preview image starts with the PNG signature.
pub(crate) fn has_png_magic(head: &[u8]) -> bool {
    head.starts_with(&PNG_MAGIC)
}

fn find_schema_token(bytes: &[u8]) -> Option<String> {
    let pos = bytes.windows(4).position(|window| window == b"SCH_")?;
    let rest = &bytes[pos..];
    let end = rest
        .iter()
        .take_while(|byte| byte.is_ascii_alphanumeric() || **byte == b'_')
        .count();
    if end <= 4 {
        return None;
    }
    String::from_utf8(rest[..end].to_vec()).ok()
}
