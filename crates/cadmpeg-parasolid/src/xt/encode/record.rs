// SPDX-License-Identifier: Apache-2.0
//! Record and attribute primitives shared by every emitted XT record family.

use cadmpeg_core::CodecError;

pub(super) fn tag(out: &mut Vec<u8>, kind: u8) {
    out.extend_from_slice(&[0, kind]);
}
pub(super) fn be16(out: &mut Vec<u8>, value: u16) {
    out.extend_from_slice(&value.to_be_bytes());
}
pub(super) fn be32(out: &mut Vec<u8>, value: u32) {
    out.extend_from_slice(&value.to_be_bytes());
}
pub(super) fn bef64(out: &mut Vec<u8>, value: f64) {
    out.extend_from_slice(&value.to_be_bytes());
}

/// Reserves one one-word attribute cell, refusing past the cell range.
pub(super) fn take_attr(next: &mut u16, label: &str) -> Result<u16, CodecError> {
    let attr = *next;
    // Bare records receive each attr and reference as a one-word cell.
    if attr > 0x7fff {
        return Err(CodecError::NotImplemented(format!(
            "{label} attribute space exhausted"
        )));
    }
    *next = next
        .checked_add(1)
        .ok_or_else(|| CodecError::NotImplemented(format!("{label} attribute space exhausted")))?;
    Ok(attr)
}
