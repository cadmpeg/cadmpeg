// SPDX-License-Identifier: Apache-2.0
//! Edits of the record table of a generated SMBH stream.

use cadmpeg_asm::asm_header;
use cadmpeg_asm::kernel_header::RefWidth;
use cadmpeg_asm::sab::Record;
use cadmpeg_asm::test_support::sab;

use crate::test_support::tokens_fixture::{t_ident, t_long, t_pos, t_ref, t_subident, t_vec};

/// The entity references of `synthetic_geometry_smbh` that fixtures point at
/// the record they add: the record index and the reference slot.
pub(crate) const BODY_ATTRIBUTE: (usize, usize) = (1, 0);
pub(crate) const BODY_TRANSFORM: (usize, usize) = (1, 4);
pub(crate) const FACE_ATTRIBUTE: (usize, usize) = (4, 0);
pub(crate) const COEDGE_ATTRIBUTE: (usize, usize) = (7, 0);
pub(crate) const COEDGE_PCURVE: (usize, usize) = (7, 7);
pub(crate) const EDGE_CURVE: (usize, usize) = (10, 5);

/// The records of the solved stream of `bytes`.
pub(crate) fn solved_records(bytes: &[u8]) -> Vec<Record> {
    sab::frame(
        bytes,
        asm_header::record_stream_start(bytes).unwrap(),
        asm_header::solved_record_limit(bytes).unwrap(),
        RefWidth::Eight,
    )
    .unwrap()
}

/// The offsets of the tokens of `record` that carry `tag`.
pub(crate) fn token_offsets(bytes: &[u8], record: &Record, tag: u8) -> Vec<usize> {
    sab::payload_token_offsets(bytes, record, RefWidth::Eight, tag).unwrap()
}

/// Points one reference at record 19, the first index after the generated
/// geometry.
pub(crate) fn point_at_added_record(bytes: &mut [u8], (record, slot): (usize, usize)) {
    let records = solved_records(bytes);
    let offset = token_offsets(bytes, &records[record], 0x0c)[slot];
    bytes[offset + 1..offset + 9].copy_from_slice(&19i64.to_le_bytes());
}

/// Inserts `records` between the solved records and the first delta state.
pub(crate) fn insert_before_history(bytes: &mut Vec<u8>, records: Vec<u8>) {
    let delta = bytes
        .windows(b"delta_state".len())
        .position(|window| window == b"delta_state")
        .unwrap()
        - 2;
    bytes.splice(delta..delta, records);
}

/// The name, attribute, history and owner fields that open a geometry record.
pub(crate) fn push_entity_head(bytes: &mut Vec<u8>, subtype: &str, base: &str) {
    t_subident(bytes, subtype);
    t_ident(bytes, base);
    t_ref(bytes, -1);
    t_long(bytes, -1);
    t_ref(bytes, -1);
}

/// A plane carrier at `origin` with normal `+z` and reference direction `+x`.
pub(crate) fn push_generated_plane(bytes: &mut Vec<u8>, origin: [f64; 3]) {
    t_ident(bytes, "plane");
    t_pos(bytes, origin);
    t_vec(bytes, [0.0, 0.0, 1.0]);
    t_vec(bytes, [1.0, 0.0, 0.0]);
    bytes.push(0x0b);
}
