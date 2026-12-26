// SPDX-License-Identifier: Apache-2.0
//! The identity of the root product definition and the scope keys of native
//! records.

use cadmpeg_ir::ids::ProductDefinitionId;

pub(crate) fn root_definition_id() -> ProductDefinitionId {
    ProductDefinitionId::compose(
        &cadmpeg_ir::identity_namespace!("shapr3d", "model", "product-definition"),
        cadmpeg_ir::identity_key!("root"),
    )
}

pub(crate) fn shape_key(row: &crate::sqlite::Row<'_, '_>, fallback: usize) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    if let Some(id) = row.get_i64("ShapeID") {
        return signed_scope('r', id);
    }
    if let Some(bytes) = row.get_bytes("ShapeID") {
        if !bytes.is_empty() {
            if let Ok(text) = std::str::from_utf8(bytes) {
                if !text.is_empty() && text.bytes().all(|b| b.is_ascii_alphanumeric()) {
                    return text.to_ascii_lowercase();
                }
            }
            let mut hex = String::with_capacity(bytes.len() * 2);
            for &b in bytes {
                hex.push(char::from(HEX[usize::from(b >> 4)]));
                hex.push(char::from(HEX[usize::from(b & 0x0f)]));
            }
            return hex;
        }
    }
    fallback.to_string()
}

pub(crate) fn signed_scope(prefix: char, id: i64) -> String {
    if id >= 0 {
        format!("{prefix}{id}")
    } else {
        let mag = id.unsigned_abs();
        format!("{prefix}n{mag}")
    }
}
