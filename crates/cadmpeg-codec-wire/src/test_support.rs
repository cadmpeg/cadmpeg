// SPDX-License-Identifier: Apache-2.0
//! Synthetic `Autodesk Alias` `.wire` header builders for tests.

use crate::container::{PREFIX_LEN, PRODUCT_OFFSET, VERSION_OFFSET, VERSION_SUB_OFFSET};

pub(crate) fn build_poweranimator_v7(prefix: [u8; PREFIX_LEN], body: &[u8]) -> Vec<u8> {
    let mut bytes = vec![0_u8; 0x27 + body.len()];
    bytes[..PREFIX_LEN].copy_from_slice(&prefix);
    bytes[PRODUCT_OFFSET..PRODUCT_OFFSET + 19].copy_from_slice(b"Alias PowerAnimator");
    bytes[VERSION_OFFSET..VERSION_OFFSET + 3].copy_from_slice(b"07.");
    bytes[0x27..].copy_from_slice(body);
    bytes
}

pub(crate) fn build_banner(
    prefix: [u8; PREFIX_LEN],
    product: &[u8],
    pad_byte: u8,
    version_at_24: [u8; 4],
    body: &[u8],
) -> Vec<u8> {
    let mut bytes = vec![0_u8; 0x28 + body.len()];
    bytes[..PREFIX_LEN].copy_from_slice(&prefix);
    bytes[PRODUCT_OFFSET..PRODUCT_OFFSET + product.len()].copy_from_slice(product);
    for slot in &mut bytes[PRODUCT_OFFSET + product.len()..VERSION_OFFSET] {
        *slot = pad_byte;
    }
    bytes[VERSION_OFFSET..VERSION_OFFSET + 4].copy_from_slice(&version_at_24);
    bytes[0x28..].copy_from_slice(body);
    bytes
}

pub(crate) fn build_studio_8_5(prefix: [u8; PREFIX_LEN], body: &[u8]) -> Vec<u8> {
    build_banner(prefix, b"Alias Studio", 0x00, *b"08.5", body)
}

pub(crate) fn build_poweranimator_9_0(prefix: [u8; PREFIX_LEN], body: &[u8]) -> Vec<u8> {
    build_banner(prefix, b"Alias PowerAnimator", 0x00, *b"09.0", body)
}

pub(crate) fn build_studio_9_0(prefix: [u8; PREFIX_LEN], body: &[u8]) -> Vec<u8> {
    build_banner(prefix, b"Alias Studio", 0x00, *b"09.0", body)
}

pub(crate) fn build_with_noncanonical_padding(
    prefix: [u8; PREFIX_LEN],
    product: &[u8],
    ver_at_25: [u8; 3],
    body: &[u8],
) -> Vec<u8> {
    let mut bytes = vec![0_u8; 0x28 + body.len()];
    bytes[..PREFIX_LEN].copy_from_slice(&prefix);
    bytes[PRODUCT_OFFSET..PRODUCT_OFFSET + product.len()].copy_from_slice(product);
    bytes[PRODUCT_OFFSET + product.len()] = 0x00;
    bytes[PRODUCT_OFFSET + product.len() + 1] = 0xAA;
    bytes[VERSION_SUB_OFFSET..VERSION_SUB_OFFSET + 3].copy_from_slice(&ver_at_25);
    bytes[0x28..].copy_from_slice(body);
    bytes
}
