// SPDX-License-Identifier: Apache-2.0
//! Strict content detection for Autodesk FBX binary and ASCII streams.

#![cfg_attr(
    not(test),
    deny(
        clippy::arithmetic_side_effects,
        clippy::disallowed_methods,
        clippy::indexing_slicing
    )
)]

use cadmpeg_core::bytes::assemble_u32_le;
use cadmpeg_ir::codec::Confidence;

/// 23-byte magic signature opening every binary FBX stream:
/// `"Kaydara FBX Binary  \0\x1a\0"`.
pub(crate) const FBX_BINARY_MAGIC: &[u8; 23] = b"Kaydara FBX Binary  \x00\x1a\x00";

/// Fixed binary header length (23-byte magic + 4-byte little-endian version).
pub(crate) const FBX_BINARY_HEADER_LEN: usize = 27;

/// Minimum admitted binary FBX version number (covers v5.8+ / v6.x / v7.x).
const BINARY_VERSION_LOWER_BOUND: u32 = 5_000;
/// Maximum admitted binary FBX version number.
const BINARY_VERSION_UPPER_BOUND: u32 = 99_999;

/// Maximum prefix bytes scanned during ASCII detection.
// resource-cap: MAX_DETECT_SCAN_BYTES = 2
const MAX_DETECT_SCAN_BYTES: usize = 64 * 1024;

/// Maximum lines inspected during ASCII detection.
// resource-cap: MAX_DETECT_SCAN_LINES = 2
const MAX_DETECT_SCAN_LINES: usize = 1_024;

/// Detected physical FBX framing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FbxProbe {
    Binary { version: u32 },
    Ascii,
}

/// Probes `bytes` for a valid FBX binary header or ASCII node-tree structure.
pub(crate) fn probe(bytes: &[u8]) -> Option<FbxProbe> {
    if let Some(version) = probe_binary(bytes) {
        return Some(FbxProbe::Binary { version });
    }
    if probe_ascii(bytes) {
        return Some(FbxProbe::Ascii);
    }
    None
}

/// Prefix confidence check.
pub(crate) fn detect(prefix: &[u8]) -> Confidence {
    if probe(prefix).is_some() {
        Confidence::High
    } else {
        Confidence::No
    }
}

/// Whole-input confidence check.
pub(crate) fn detect_whole(bytes: &[u8]) -> Confidence {
    detect(bytes)
}

/// Checks the 27-byte binary FBX magic + version header.
pub(crate) fn probe_binary(bytes: &[u8]) -> Option<u32> {
    if bytes.get(..FBX_BINARY_MAGIC.len())? != FBX_BINARY_MAGIC {
        return None;
    }
    let version_bytes: [u8; 4] = bytes.get(23..FBX_BINARY_HEADER_LEN)?.try_into().ok()?;
    let version = assemble_u32_le(version_bytes);
    if !(BINARY_VERSION_LOWER_BOUND..=BINARY_VERSION_UPPER_BOUND).contains(&version) {
        return None;
    }
    Some(version)
}

/// Checks whether `bytes` starts like an FBX ASCII document while rejecting
/// unrelated text formats (XML, STEP, USDA, OBJ, VDA-FS, DXF, JSON, `OpenSCAD`).
fn probe_ascii(bytes: &[u8]) -> bool {
    let window_len = bytes.len().min(MAX_DETECT_SCAN_BYTES);
    let Some(mut window) = bytes.get(..window_len) else {
        return false;
    };
    if let Some(stripped) = window.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
        window = stripped;
    }
    if window.is_empty() || window.contains(&0) {
        return false;
    }

    // Reject if invalid UTF-8 across the inspected window (trimming a possibly
    // split trailing multi-byte sequence when truncated at MAX_DETECT_SCAN_BYTES).
    let text = match std::str::from_utf8(window) {
        Ok(s) => s,
        Err(err) => {
            if err.error_len().is_some() {
                return false;
            }
            let Some(valid) = window.get(..err.valid_up_to()) else {
                return false;
            };
            match std::str::from_utf8(valid) {
                Ok(s) => s,
                Err(_) => return false,
            }
        }
    };

    let trimmed_start = text.trim_start();
    if trimmed_start.is_empty() {
        return false;
    }
    // Fast rejection of XML, JSON, STEP, USDA, and other non-FBX prefixes.
    if trimmed_start.starts_with('<')
        || trimmed_start.starts_with('{')
        || trimmed_start.starts_with('[')
        || trimmed_start.starts_with("#usda")
        || trimmed_start.starts_with("ISO-10303-21")
    {
        return false;
    }

    let mut has_fbx_comment = false;
    let mut has_header_extension = false;
    let mut has_header_field = false;
    let mut has_objects = false;
    let mut has_global_settings = false;
    let mut has_connections = false;
    let mut has_definitions = false;
    let mut has_documents = false;
    let mut has_takes = false;
    let mut has_mesh_child = false;
    let mut seen_non_comment_section = false;

    for line in text.lines().take(MAX_DETECT_SCAN_LINES) {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Some(comment) = trimmed.strip_prefix(';') {
            let comment = comment.trim_start();
            if comment.starts_with("FBX ")
                && comment.as_bytes().get(4).is_some_and(u8::is_ascii_digit)
            {
                has_fbx_comment = true;
            }
            continue;
        }

        // First non-comment, non-blank line must look like an FBX node header (`Ident: ...`)
        // rather than OBJ (`v ...`, `f ...`), OpenSCAD (`cube(...);`), VDA (`P1 = POINT / ...`), etc.
        if !seen_non_comment_section {
            seen_non_comment_section = true;
            if !starts_with_fbx_node_key(trimmed) {
                return false;
            }
        }

        if is_block_section(trimmed, "FBXHeaderExtension") {
            has_header_extension = true;
        } else if is_block_section(trimmed, "Objects") {
            has_objects = true;
        } else if is_block_section(trimmed, "GlobalSettings") {
            has_global_settings = true;
        } else if is_block_section(trimmed, "Connections") {
            has_connections = true;
        } else if is_block_section(trimmed, "Definitions") {
            has_definitions = true;
        } else if is_block_section(trimmed, "Documents") {
            has_documents = true;
        } else if is_block_section(trimmed, "Takes") {
            has_takes = true;
        } else if trimmed.starts_with("FBXHeaderVersion:")
            || trimmed.starts_with("FBXVersion:")
            || trimmed.starts_with("CreationTimeStamp:")
        {
            has_header_field = true;
        } else if trimmed.starts_with("Geometry:")
            || trimmed.starts_with("Model:")
            || trimmed.starts_with("Vertices:")
            || trimmed.starts_with("PolygonVertexIndex:")
            || trimmed.starts_with("Properties70:")
            || trimmed.starts_with("Properties60:")
        {
            has_mesh_child = true;
        }
    }

    let section_count = [
        has_header_extension,
        has_objects,
        has_global_settings,
        has_connections,
        has_definitions,
        has_documents,
        has_takes,
    ]
    .into_iter()
    .filter(|&present| present)
    .count();

    if has_header_extension && (has_header_field || has_fbx_comment || section_count >= 2) {
        return true;
    }
    if has_fbx_comment && section_count >= 1 {
        return true;
    }
    if has_objects && (section_count >= 2 || has_mesh_child) {
        return true;
    }
    false
}

fn starts_with_fbx_node_key(line: &str) -> bool {
    let Some((key, _rest)) = line.split_once(':') else {
        return false;
    };
    let key = key.trim();
    key.as_bytes().first().is_some_and(u8::is_ascii_alphabetic)
        && key
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

fn is_block_section(line: &str, name: &str) -> bool {
    let Some(rest) = line.strip_prefix(name) else {
        return false;
    };
    let Some(after_colon) = rest.trim_start().strip_prefix(':') else {
        return false;
    };
    let tail = after_colon.trim();
    tail.is_empty() || tail.starts_with('{') || tail.ends_with('{')
}
