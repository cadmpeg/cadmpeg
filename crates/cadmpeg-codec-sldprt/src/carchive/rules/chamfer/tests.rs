// SPDX-License-Identifier: Apache-2.0

use super::identity_tail;
use crate::test_support::carchive::read_with_classes;
use cadmpeg_test_support::bytes::push_fields;
use std::collections::HashMap;
use std::sync::Arc;

const SURFACE_ID_REP: &[u8] = b"\xff\xff\x01\x00\x10\x00moSurfaceIdRep_c";
const OWNER: &[u8] = b"\xff\xff\x01\x00\x06\x00moFR_c";

fn identity_lead_bytes(count: u32) -> Vec<u8> {
    let mut bytes = Vec::new();
    for word in [7_u32, 1, 7] {
        bytes.extend_from_slice(&word.to_le_bytes());
    }
    bytes.extend_from_slice(&[0; 50]);
    bytes.extend_from_slice(&count.to_le_bytes());
    bytes
}

fn surface_id_rep() -> Vec<u8> {
    let mut bytes = SURFACE_ID_REP.to_vec();
    bytes.extend_from_slice(&[0, 0]);
    bytes.extend_from_slice(OWNER);
    push_fields(&mut bytes, "00 00 u32:3 u32:4");
    bytes
}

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

#[test]
fn a_chamfer_without_full_first_edge_lists_records_the_omission() {
    use super::chamfer;
    use crate::test_support::carchive::{named_feature_object, AFTER_NAMED_OBJECT};

    let mut bytes = named_feature_object(false, true);
    bytes.truncate(bytes.len() - AFTER_NAMED_OBJECT.len());
    bytes.extend_from_slice(&[0; 4]);
    bytes.extend_from_slice(&[0; 58]);
    bytes.extend_from_slice(&[0x02, 0x00]); // back-ref to moPMarkRecord_c
    bytes.extend_from_slice(&[0x03, 0x80]); // suObList (empty selected)
    bytes.extend_from_slice(&0_u32.to_le_bytes());
    bytes.extend_from_slice(&[0x04, 0x80, 0x05, 0x80]); // moCompEdge_c + moUnitComponent_c
    bytes.extend_from_slice(&2_u16.to_le_bytes()); // PART_ROOT
    bytes.extend_from_slice(&0_u16.to_le_bytes());
    bytes.extend_from_slice(&[0; 39]); // UNIT_COMPONENT_LEAD
    bytes.extend_from_slice(&[0xff; 16]);
    bytes.extend_from_slice(&[0; 20]);
    bytes.extend_from_slice(&17_000_u32.to_le_bytes());
    bytes.extend_from_slice(&[0; 3]); // compedge u8 + null edge ref ptr
    bytes.extend_from_slice(&[0; 66]); // CHAMFER_END_ZEROS
    bytes.extend_from_slice(&1_u32.to_le_bytes()); // word
    bytes.extend_from_slice(&[6, 0, 0, 0, 0, 0]); // CHAMFER_END_HEAD
    bytes.extend_from_slice(&[0; 34]); // end block zeros to stream end
    let classes = HashMap::from([
        (1, Arc::from("moNodeName_c")),
        (2, Arc::from("moPMarkRecord_c")),
        (3, Arc::from("suObList")),
        (4, Arc::from("moCompEdge_c")),
        (5, Arc::from("moUnitComponent_c")),
    ]);
    let (res, chamfers, assumptions) = read_with_classes(&bytes, classes, 6, Some(17_000), |r| {
        r.objs.insert(2, Arc::from("moPMarkRecord_c"));
        let res = chamfer(r);
        (res, r.chamfers.clone(), r.layout_assumptions.clone())
    });
    assert!(res.is_ok(), "{res:?}");
    assert!(chamfers.is_empty());
    assert!(
        assumptions.iter().any(|note| {
            note.contains("first edge resolved to") && note.contains("dropped walked record")
        }),
        "{assumptions:?}"
    );
}
