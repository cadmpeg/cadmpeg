// SPDX-License-Identifier: Apache-2.0

use super::identity_tail;
use crate::test_support::carchive::read_with_classes;
use std::collections::HashMap;
use std::sync::Arc;

/// The declaration of the first identity rep of a surface-identity tail.
const SURFACE_ID_REP: &[u8] = b"\xff\xff\x01\x00\x10\x00moSurfaceIdRep_c";
/// The declaration of the `moFR_c` object that an identity rep holds.
const OWNER: &[u8] = b"\xff\xff\x01\x00\x06\x00moFR_c";

/// A surface-identity lead whose count lists `count` identity reps.
fn identity_lead_bytes(count: u32) -> Vec<u8> {
    let mut bytes = Vec::new();
    for word in [7_u32, 1, 7] {
        bytes.extend_from_slice(&word.to_le_bytes());
    }
    bytes.extend_from_slice(&[0; 50]);
    bytes.extend_from_slice(&count.to_le_bytes());
    bytes
}

/// One `moSurfaceIdRep_c` object: a null producer word and its `moFR_c`.
fn surface_id_rep() -> Vec<u8> {
    let mut bytes = SURFACE_ID_REP.to_vec();
    bytes.extend_from_slice(&[0, 0]);
    bytes.extend_from_slice(OWNER);
    bytes.extend_from_slice(&[0, 0]);
    bytes.extend_from_slice(&3_u32.to_le_bytes());
    bytes.extend_from_slice(&4_u32.to_le_bytes());
    bytes
}

/// Whether a tail stands in `bytes` with the class map `known`, the position after it and the tails
/// read.
fn read_tail(bytes: &[u8], known: HashMap<u32, Arc<str>>) -> (bool, usize, Vec<(u32, u16)>) {
    read_with_classes(bytes, known, 0, None, |reader| {
        let found = identity_tail(reader).expect("the walk goes on");
        (found, reader.p, reader.chamfer_identity_tails.clone())
    })
}

#[test]
fn a_surface_identity_tail_of_more_reps_than_the_stream_holds_is_not_read() {
    let mut bytes = identity_lead_bytes(u32::MAX);
    bytes.extend(surface_id_rep());
    bytes.extend_from_slice(&[0, 0]);
    assert_eq!(read_tail(&bytes, HashMap::new()), (false, 0, Vec::new()));
}
