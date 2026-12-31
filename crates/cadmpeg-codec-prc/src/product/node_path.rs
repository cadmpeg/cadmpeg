// SPDX-License-Identifier: Apache-2.0
//! PDF 3D view node-name encoding and lookup for PRC entities.
//!
//! A 3D PDF view identifies a PRC node by `<display_name>.<hex_ref>`, where
//! `<hex_ref>` bit-packs one or two entity references using PRC's variable-
//! length unsigned integer coding (1-bit continue flag followed by 8-bit
//! little-endian chunks, terminated by a 0 bit), zero-padded to whole bytes as
//! lowercase hexadecimal. An entity reference encodes six integers: the file
//! structure's four UUID words, the entity type tag, and the entity's unique
//! identifier inside that file structure.
//!
//! A product occurrence carries one reference (or `node.<ref><ref>` when
//! unnamed). A representation item or markup carries its own reference
//! concatenated with its owning occurrence's reference.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::BTreeMap;

use crate::model::common::Uuid128;

/// Display name used by 3D PDF views for unnamed product occurrences.
pub(super) const UNNAMED_OCCURRENCE_LABEL: &str = "node";

/// Lowercase hexadecimal reference for one PRC entity.
pub(super) fn encode_reference(fs_uuid: Uuid128, entity_type: u32, unique_id: u32) -> String {
    let mut bits = BitPacker::default();
    for word in [
        fs_uuid[0],
        fs_uuid[1],
        fs_uuid[2],
        fs_uuid[3],
        entity_type,
        unique_id,
    ] {
        bits.write_varuint(word);
    }
    bits.finish_hex()
}

/// The PDF node name of a product occurrence whose reference is `reference`.
pub(super) fn occurrence_node_name(display_name: &str, reference: &str) -> String {
    if display_name.is_empty() {
        format!("{UNNAMED_OCCURRENCE_LABEL}.{reference}{reference}")
    } else {
        format!("{display_name}.{reference}")
    }
}

/// The identifier that ends the node name of a product occurrence.
pub(super) fn occurrence_identifier(display_name: &str, reference: &str) -> String {
    if display_name.is_empty() {
        format!("{reference}{reference}")
    } else {
        reference.to_owned()
    }
}

/// The PDF node name of a representation item or markup with the reference
/// `item`, shown under the occurrence with the reference `occurrence`.
pub(super) fn item_node_name(display_name: &str, item: &str, occurrence: &str) -> String {
    format!("{display_name}.{item}{occurrence}")
}

/// Returns the lowercase hexadecimal identifier suffix after the last `.`, or
/// `None` when the name does not end with a valid hex reference.
pub(super) fn identifier_of(node_name: &str) -> Option<&str> {
    let (_, suffix) = node_name.rsplit_once('.')?;
    if suffix.len() < 2 || (suffix.len() & 1) != 0 {
        return None;
    }
    if suffix
        .bytes()
        .all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f'))
    {
        Some(suffix)
    } else {
        None
    }
}

/// Resolves a PDF `/Type /3DNode` `/N` name against an index keyed by hex
/// identifier, refusing viewer-synthesized folder names that append a
/// dot-separated suffix onto a matched occurrence's display name.
pub(super) fn resolve_pdf_node<'a, T>(
    pdf_name: &str,
    by_identifier: &'a BTreeMap<String, (String, T)>,
) -> Option<&'a T> {
    let ident = identifier_of(pdf_name)?;
    let (scene_name, target) = by_identifier.get(ident)?;
    if scene_name != pdf_name {
        let pdf_prefix_len = pdf_name.len().checked_sub(ident.len())?.checked_sub(1)?;
        let scene_prefix_len = scene_name.len().checked_sub(ident.len())?.checked_sub(1)?;
        let pdf_prefix = pdf_name.get(..pdf_prefix_len)?;
        let scene_prefix = scene_name.get(..scene_prefix_len)?;
        if pdf_prefix.len() > scene_prefix.len()
            && pdf_prefix.starts_with(scene_prefix)
            && pdf_prefix.as_bytes().get(scene_prefix.len()) == Some(&b'.')
        {
            return None;
        }
    }
    Some(target)
}

/// Decodes one PRC variable-length unsigned integer starting at `bit_pos` in
/// `bytes`, returning `(value, next_bit_pos)`.
#[cfg(test)]
fn decode_varuint(bytes: &[u8], mut bit_pos: usize) -> Option<(u32, usize)> {
    let mut value = 0_u32;
    let mut shift = 0_u32;
    loop {
        let cont = get_bit(bytes, bit_pos)?;
        bit_pos = bit_pos.checked_add(1)?;
        if !cont {
            return Some((value, bit_pos));
        }
        if shift >= 32 {
            return None;
        }
        let mut chunk = 0_u32;
        for _ in 0..8 {
            let bit = u32::from(get_bit(bytes, bit_pos)?);
            bit_pos = bit_pos.checked_add(1)?;
            chunk = (chunk << 1) | bit;
        }
        value |= chunk << shift;
        shift = shift.checked_add(8)?;
    }
}

#[cfg(test)]
fn get_bit(bytes: &[u8], bit_pos: usize) -> Option<bool> {
    let byte = *bytes.get(bit_pos >> 3)?;
    Some(((byte >> (7 - (bit_pos & 7))) & 1) != 0)
}

#[derive(Default)]
struct BitPacker {
    bytes: Vec<u8>,
    bit_pos: usize,
}

impl BitPacker {
    fn write_bit(&mut self, value: bool) {
        let byte_idx = self.bit_pos >> 3;
        let bit_off = self.bit_pos & 7;
        if byte_idx >= self.bytes.len() {
            self.bytes.push(0);
        }
        if value {
            if let Some(slot) = self.bytes.get_mut(byte_idx) {
                *slot |= 0x80_u8 >> bit_off;
            }
        }
        if let Some(next) = self.bit_pos.checked_add(1) {
            self.bit_pos = next;
        }
    }

    fn write_varuint(&mut self, mut value: u32) {
        while value != 0 {
            self.write_bit(true);
            for shift in (0..8).rev() {
                self.write_bit(((value >> shift) & 1) != 0);
            }
            value >>= 8;
        }
        self.write_bit(false);
    }

    fn finish_hex(self) -> String {
        const HEX: &[u8; 16] = b"0123456789abcdef";
        let cap = self.bytes.len().checked_mul(2).unwrap_or(0);
        let mut out = String::with_capacity(cap);
        for b in self.bytes {
            out.push(char::from(HEX[usize::from(b >> 4)]));
            out.push(char::from(HEX[usize::from(b & 0x0F)]));
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex_to_bytes(hex: &str) -> Vec<u8> {
        let mut out = Vec::with_capacity(hex.len() / 2);
        let raw = hex.as_bytes();
        let mut i = 0;
        while i + 1 < raw.len() {
            let pair = std::str::from_utf8(&raw[i..i + 2]).expect("ascii hex");
            out.push(u8::from_str_radix(pair, 16).expect("valid hex byte"));
            i += 2;
        }
        out
    }

    #[test]
    fn encodes_all_zero_reference_to_single_zero_byte() {
        // Six zero values encode as six 0 bits, padded to 0x00.
        assert_eq!(encode_reference([0, 0, 0, 0], 0, 0), "00");
    }

    #[test]
    fn encodes_and_decodes_six_field_reference_round_trip() {
        let uuid = [0x0102_0304, 0, 0x0000_0002, 0xA5A5_5A5A];
        let hex = encode_reference(uuid, 310, 42);
        assert_eq!(hex.len() % 2, 0);
        let bytes = hex_to_bytes(&hex);
        let mut pos = 0;
        let mut decoded = [0_u32; 6];
        for slot in &mut decoded {
            let (v, next) = decode_varuint(&bytes, pos).expect("valid varuint");
            *slot = v;
            pos = next;
        }
        assert_eq!(decoded, [uuid[0], uuid[1], uuid[2], uuid[3], 310, 42]);
        assert!(bytes.len() * 8 - pos < 8);
    }

    #[test]
    fn unnamed_occurrence_repeats_reference_and_folders_do_not_match() {
        let uuid = [1, 2, 3, 4];
        let occ_ref = encode_reference(uuid, 310, 7);
        let unnamed = occurrence_node_name("", &occ_ref);
        assert_eq!(unnamed, format!("node.{occ_ref}{occ_ref}"));
        assert_eq!(
            identifier_of(&unnamed),
            Some(occurrence_identifier("", &occ_ref).as_str())
        );

        let named = occurrence_node_name("Bracket", &occ_ref);
        let mut index = BTreeMap::new();
        index.insert(occ_ref.clone(), (named.clone(), 99_usize));
        assert_eq!(resolve_pdf_node(&named, &index), Some(&99));
        // A different display name with the same hex ID still resolves.
        assert_eq!(
            resolve_pdf_node(&format!("Renamed.{occ_ref}"), &index),
            Some(&99)
        );
        // A viewer folder extending the occurrence name with a dot suffix is excluded.
        assert_eq!(
            resolve_pdf_node(&format!("Bracket.3D PMI.{occ_ref}"), &index),
            None
        );
    }

    #[test]
    fn rejects_invalid_identifier_suffixes() {
        assert_eq!(identifier_of("PlainName"), None);
        assert_eq!(identifier_of("Bad.abc"), None); // odd length
        assert_eq!(identifier_of("Bad.ABCD"), None); // uppercase
        assert_eq!(identifier_of("Bad.zz"), None);
        assert_eq!(identifier_of("Ok.0a1f"), Some("0a1f"));
    }
}
